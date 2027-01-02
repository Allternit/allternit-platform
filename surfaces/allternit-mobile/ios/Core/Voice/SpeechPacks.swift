import Combine
import Foundation
import Network
import os
import UIKit
import zlib

/// Model files of one language, for `TinyAsrModels`.
struct TinyAsrPaths: Equatable, Sendable {
    let model: String
    let vad: String
    let code: String
    let packId: String
}

/// TinyASR's packs on disk: `voice/tinyasr-base` and `voice/tinyasr-<id>`, each
/// with a marker written last. Gzip files, checked before they are unpacked
/// (services/voice/spec/API.md, "Gzip manifest entry").
enum TinyAsrPack {
    private typealias Catalog = SpeechCatalog.TinyAsr
    private static let mirror = "https://runtime.allternit.com/voice-packs/v1"

    private struct Folder {
        let url: URL
        let files: [Catalog.ModelFile]
        var marker: URL { url.appendingPathComponent(".ready") }
        /// Names the exact files, so a newer catalog downloads its own.
        var stamp: Data { Data(files.map(\.sha256).joined(separator: "\n").utf8) }
        var isInstalled: Bool {
            (try? Data(contentsOf: marker)) == stamp
                && files.allSatisfy { FileManager.default.fileExists(atPath: url.appendingPathComponent($0.file).path) }
        }
        var bytes: Int64 { files.reduce(0) { $0 + $1.bytes } }
    }

    static let defaultRoot = FileManager.default
        .urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        .appendingPathComponent("voice", isDirectory: true)

    private static func folders(_ packId: String, root: URL) -> [Folder] {
        guard let pack = Catalog.packs.first(where: { $0.id == packId }) else { return [] }
        return [Folder(url: root.appendingPathComponent("tinyasr-base", isDirectory: true), files: Catalog.base),
                Folder(url: root.appendingPathComponent("tinyasr-\(packId)", isDirectory: true), files: [pack.model])]
    }

    static func isInstalled(_ packId: String, root: URL = defaultRoot) -> Bool {
        let folders = folders(packId, root: root)
        return !folders.isEmpty && folders.allSatisfy(\.isInstalled)
    }

    /// nil until the language's pack is installed.
    static func paths(_ language: RecognitionLanguage, root: URL = defaultRoot) -> TinyAsrPaths? {
        guard let code = language.code, let packId = language.packId, isInstalled(packId, root: root) else { return nil }
        let folders = folders(packId, root: root)
        return TinyAsrPaths(model: folders[1].url.appendingPathComponent(folders[1].files[0].file).path,
                            vad: folders[0].url.appendingPathComponent(folders[0].files[0].file).path,
                            code: code, packId: packId)
    }

    /// The folders that go with a pack: its own, and the shared base files
    /// with the last one.
    private static func removable(_ packId: String, keepBase: Bool, root: URL) -> [Folder] {
        let others = Catalog.packs.contains { $0.id != packId && folders($0.id, root: root)[1].isInstalled }
        return Array(folders(packId, root: root).dropFirst(keepBase || others ? 1 : 0))
    }

    /// Bytes on disk that removing the pack gives back.
    static func bytesFreed(_ packId: String, keepBase: Bool = false, root: URL = defaultRoot) -> Int64 {
        removable(packId, keepBase: keepBase, root: root).reduce(0) { sum, folder in
            folder.files.reduce(sum) {
                let size = try? folder.url.appendingPathComponent($1.file).resourceValues(forKeys: [.fileSizeKey]).fileSize
                return $0 + Int64(size ?? 0)
            }
        }
    }

    /// Step one of removing: nothing can load the pack any more.
    static func unmark(_ packId: String, root: URL = defaultRoot) throws {
        guard let folder = folders(packId, root: root).last, FileManager.default.fileExists(atPath: folder.marker.path) else { return }
        try FileManager.default.removeItem(at: folder.marker)
    }

    /// Step two, once no model uses it: its files and nothing else.
    static func delete(_ packId: String, keepBase: Bool, root: URL = defaultRoot) throws {
        for folder in removable(packId, keepBase: keepBase, root: root)
        where FileManager.default.fileExists(atPath: folder.url.path) {
            try FileManager.default.removeItem(at: folder.url)
        }
    }

    /// Folders a removal or download left without a marker.
    static func sweep(except active: String?, root: URL = defaultRoot) {
        for pack in Catalog.packs where pack.id != active {
            let folder = folders(pack.id, root: root)[1]
            if !FileManager.default.fileExists(atPath: folder.marker.path) { try? FileManager.default.removeItem(at: folder.url) }
        }
    }

    /// What is still to download.
    static func missingBytes(_ packId: String, root: URL = defaultRoot) -> Int64 {
        folders(packId, root: root).filter { !$0.isInstalled }.reduce(0) { $0 + $1.bytes }
    }

    static func install(_ packId: String, root: URL = defaultRoot, session: URLSession,
                        progress: @escaping @Sendable (Double) -> Void) async throws {
        let fm = FileManager.default
        let missing = folders(packId, root: root).filter { !$0.isInstalled }
        let total = missing.reduce(0) { $0 + $1.bytes }
        var done: Int64 = 0
        for folder in missing {
            try fm.createDirectory(at: folder.url, withIntermediateDirectories: true)
            var excluded = folder.url
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try? excluded.setResourceValues(values)
            try? fm.removeItem(at: folder.marker)
            for file in folder.files {
                let before = done
                let gz = try await download(file, session: session) {
                    progress(min(1, Double(before + $0) / Double(total)))
                }
                defer { try? fm.removeItem(at: gz) }
                let target = folder.url.appendingPathComponent(file.file)
                let part = target.appendingPathExtension("part")
                defer { try? fm.removeItem(at: part) }
                try gunzip(gz, to: part)
                try? fm.removeItem(at: target)
                try fm.moveItem(at: part, to: target)
                done += file.bytes
            }
            try folder.stamp.write(to: folder.marker, options: .atomic)
        }
    }

    /// Our mirror first, then the pinned upstream; a custom base is used alone.
    /// Returns a verified gzip file that the caller deletes.
    private static func download(_ file: Catalog.ModelFile, session: URLSession,
                                 written: @escaping @Sendable (Int64) -> Void) async throws -> URL {
        var urls = ["\(mirror)/\(file.asset)", file.upstream]
        if let base = Bundle.main.object(forInfoDictionaryKey: "ALLTERNIT_VOICE_MODEL_BASE") as? String,
           !base.isEmpty, !base.hasPrefix("$(") {
            urls = ["\(base.hasSuffix("/") ? String(base.dropLast()) : base)/\(file.asset)"]
        }
        var failure: Error = VoicePackError.badURL
        for address in urls {
            try Task.checkCancellation()
            guard let url = URL(string: address) else { continue }
            do {
                let (tmp, response) = try await session.download(from: url, delegate: ProgressDelegate(onWritten: written))
                do {
                    let status = (response as? HTTPURLResponse)?.statusCode ?? 0
                    guard status == 200 else { throw VoicePackError.http(status) }
                    guard try VoicePackManager.sha256(of: tmp) == file.sha256 else { throw VoicePackError.checksum(file.file) }
                    return tmp
                } catch {
                    try? FileManager.default.removeItem(at: tmp)
                    throw error
                }
            } catch {
                if Task.isCancelled { throw CancellationError() }
                failure = error
            }
        }
        throw failure
    }

    /// Streams `source` into `target`; neither file is ever whole in memory.
    static func gunzip(_ source: URL, to target: URL) throws {
        FileManager.default.createFile(atPath: target.path, contents: nil)
        let input = try FileHandle(forReadingFrom: source)
        defer { try? input.close() }
        let output = try FileHandle(forWritingTo: target)
        defer { try? output.close() }

        var stream = z_stream()
        // 16: a gzip header, whose crc zlib checks too
        guard inflateInit2_(&stream, 16 + MAX_WBITS, ZLIB_VERSION, Int32(MemoryLayout<z_stream>.size)) == Z_OK else {
            throw VoicePackError.incomplete
        }
        defer { inflateEnd(&stream) }
        var chunk = [UInt8](repeating: 0, count: 1 << 18)
        var status = Z_OK
        while status != Z_STREAM_END, var data = try input.read(upToCount: 1 << 18), !data.isEmpty {
            let count = data.count
            try data.withUnsafeMutableBytes { bytes in
                stream.next_in = bytes.bindMemory(to: UInt8.self).baseAddress
                stream.avail_in = uInt(count)
                repeat {
                    let room = chunk.count
                    try chunk.withUnsafeMutableBufferPointer { out in
                        stream.next_out = out.baseAddress
                        stream.avail_out = uInt(room)
                        status = inflate(&stream, Z_NO_FLUSH)
                        // Z_BUF_ERROR: it only needs more input
                        guard status == Z_OK || status == Z_STREAM_END || status == Z_BUF_ERROR else {
                            throw VoicePackError.checksum(source.lastPathComponent)
                        }
                        try output.write(contentsOf: UnsafeRawBufferPointer(rebasing: UnsafeRawBufferPointer(out)[..<(room - Int(stream.avail_out))]))
                    }
                } while stream.avail_out == 0 && status != Z_STREAM_END
            }
        }
        guard status == Z_STREAM_END else { throw VoicePackError.incomplete }
    }
}

enum SpeechPackState: Equatable {
    case missing
    /// Downloads by itself once there is a network it may use.
    case waitingForWifi
    case downloading(Double)
    case ready
    case failed(String)
}

/// Gets the speech language's pack in the background and reports real
/// progress. Does nothing until the catalog's `light` is TinyASR.
@MainActor
final class SpeechPacks: ObservableObject {
    static let shared = SpeechPacks()

    @Published private var states: [String: SpeechPackState] = [:]
    /// The cellular question is on screen.
    private(set) var isAsking = false
    /// Packs this build couldn't load; the next recognizer serves them until relaunch.
    private var unusable: Set<String> = []
    private var active: (packId: String, run: UUID, task: Task<Void, Never>)?

    /// The pack id, sent before a pack is removed: whoever listens with it stops now.
    let willRemove = PassthroughSubject<String, Never>()
    /// Packs the person removed. Only picking a language brings one back.
    private static let removedKey = "allternit-speech-packs-removed"
    private static let askedKey = "allternit-speech-cellular-asked"
    private static let log = Logger(subsystem: "com.allternit.app", category: "voice-packs")

    private static func list(_ key: String) -> [String] { UserDefaults.standard.stringArray(forKey: key) ?? [] }
    private static func set(_ packId: String, in key: String, to on: Bool) {
        UserDefaults.standard.set(list(key).filter { $0 != packId } + (on ? [packId] : []), forKey: key)
    }

    func state(_ language: RecognitionLanguage) -> SpeechPackState {
        guard let packId = language.packId else { return .missing }
        if let state = states[packId] { return state }
        return TinyAsrPack.isInstalled(packId) ? .ready : .missing
    }

    /// Model paths when this language can be recognized right now.
    func paths(_ language: RecognitionLanguage) -> TinyAsrPaths? {
        guard let packId = language.packId, !unusable.contains(packId) else { return nil }
        return TinyAsrPack.paths(language)
    }

    func markUnusable(_ language: RecognitionLanguage, _ error: Error) {
        guard let packId = language.packId else { return }
        unusable.insert(packId)
        Self.log.error("TinyASR pack \(packId, privacy: .public) didn't load: \(error.localizedDescription, privacy: .public)")
    }

    /// App launch: quietly, and never over cellular.
    func start() {
        guard LightListening.usesTinyAsr,
              ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] == nil else { return }
        TinyAsrPack.sweep(except: nil)
        fetch(.current, asking: false)
    }

    /// The person chose this language (nil: System default) in a list. That
    /// downloads its pack, also one they removed; choosing the same one again
    /// gives a failed or waiting download another go.
    func pick(_ choice: SpeechLanguage?) {
        let again = SettingsStore.shared.speechLanguage == choice
        if !again { SettingsStore.shared.speechLanguage = choice }
        let language = RecognitionLanguage.current
        if let packId = language.packId { Self.set(packId, in: Self.removedKey, to: false) }
        fetch(language, asking: true, again: again)
    }

    // MARK: - Removing

    /// "English, Spanish, Italian, and Portuguese": everything that goes with a pack.
    static func languageNames(_ packId: String) -> String {
        var seen: Set<String> = []
        return SpeechLanguage.allCases
            .map { RecognitionLanguage($0.rawValue, picked: true) }
            .filter { $0.packId == packId && seen.insert($0.name).inserted }
            .map(\.name)
            .formatted(.list(type: .and))
    }

    /// A download in progress needs the shared base files.
    private func keepsBase(_ packId: String) -> Bool { active.map { $0.packId != packId } ?? false }

    func bytesFreed(_ packId: String) -> Int64 { TinyAsrPack.bytesFreed(packId, keepBase: keepsBase(packId)) }

    /// Stops whoever listens with the pack, waits until its models are out of
    /// memory, then deletes it. It stays away until a language of it is picked.
    func remove(_ packId: String) async {
        Self.set(packId, in: Self.removedKey, to: true)
        Self.set(packId, in: Self.askedKey, to: false)
        do {
            try TinyAsrPack.unmark(packId)
            states[packId] = .missing
            unusable.remove(packId)
            willRemove.send(packId)
            await TinyAsrModels.unloaded(packId)
            // Picked again in the meantime: the new download owns the folder.
            guard Self.list(Self.removedKey).contains(packId) else { return }
            try TinyAsrPack.delete(packId, keepBase: keepsBase(packId))
        } catch {
            Self.log.error("Removing \(packId, privacy: .public): \(error.localizedDescription, privacy: .public)")
            states[packId] = nil
            NativeDeleteCenter.shared.message = "Couldn't remove the download. \(error.localizedDescription)"
        }
    }

    /// Downloads the language's pack if it isn't here. `asking`: the person is
    /// using speech now, so on cellular they are asked, once per pack;
    /// `again` asks even if they chose to wait before (they tapped the language).
    func fetch(_ language: RecognitionLanguage, asking: Bool, again: Bool = false) {
        guard LightListening.usesTinyAsr, let packId = language.packId else { return }
        if TinyAsrPack.isInstalled(packId) {
            Self.removeMoonshine(ifReplacedBy: packId)
            return
        }
        guard !Self.list(Self.removedKey).contains(packId) else { return }
        if let active, active.packId == packId, isAsking || !asking || state(language) != .waitingForWifi { return }
        // Only the language in use is worth the data.
        if let active, active.packId != packId { states[active.packId] = nil }
        active?.task.cancel()
        let run = UUID()
        states[packId] = .downloading(0)
        let task = Task { await self.download(packId, language: language, run: run, asking: asking, again: again) }
        active = (packId, run, task)
    }

    private func download(_ packId: String, language: RecognitionLanguage, run: UUID, asking: Bool, again: Bool) async {
        let isCurrent = { [weak self] in self?.active?.run == run }
        var cellular = false
        let network = await Self.network()
        guard isCurrent() else { return }
        if network != .free {
            states[packId] = .waitingForWifi
            let asked = Self.list(Self.askedKey)
            if network == .metered, asking, again || !asked.contains(packId) {
                isAsking = true
                let answer = await Self.askForCellular(language, bytes: TinyAsrPack.missingBytes(packId))
                isAsking = false
                if let answer {
                    Self.set(packId, in: Self.askedKey, to: true)
                    cellular = answer
                }
            }
            guard isCurrent() else { return }
        }
        let config = URLSessionConfiguration.default
        config.allowsExpensiveNetworkAccess = cellular
        config.allowsConstrainedNetworkAccess = cellular
        config.waitsForConnectivity = !cellular
        let session = URLSession(configuration: config)
        defer { session.finishTasksAndInvalidate() }
        do {
            try await TinyAsrPack.install(packId, session: session) { [weak self] progress in
                Task { @MainActor in
                    // A late report must not hide the end.
                    guard let self, self.active?.run == run else { return }
                    self.states[packId] = .downloading(progress)
                }
            }
            guard isCurrent() else { return }
            states[packId] = .ready
            Self.removeMoonshine(ifReplacedBy: packId)
        } catch {
            guard isCurrent() else { return }
            states[packId] = error is CancellationError ? .missing : .failed(error.localizedDescription)
            Self.log.error("TinyASR pack \(packId, privacy: .public): \(error.localizedDescription, privacy: .public)")
        }
        active = nil
    }

    /// Moonshine is the English backup, so it goes only once a verified pack does English.
    private static func removeMoonshine(ifReplacedBy packId: String) {
        guard packId == SpeechCatalog.TinyAsr.languagePack["en"], TinyAsrPack.isInstalled(packId) else { return }
        try? FileManager.default.removeItem(
            at: VoicePackManager.defaultRoot(.detector).appendingPathComponent(VoicePackSpec.moonshineDir))
    }

    // MARK: - Cellular

    private enum NetworkKind { case free, metered, offline }

    private static func network() async -> NetworkKind {
        for await path in NWPathMonitor() {
            guard path.status == .satisfied else { return .offline }
            return path.isExpensive || path.isConstrained ? .metered : .free
        }
        return .offline
    }

    /// nil: the question couldn't be shown, so it still counts as not asked.
    private static func askForCellular(_ language: RecognitionLanguage, bytes: Int64) async -> Bool? {
        guard let top = MessageComposer.topViewController(), !(top is UIAlertController) else { return nil }
        let size = ByteCountFormatter.string(fromByteCount: bytes, countStyle: .decimal)
        return await withCheckedContinuation { answer in
            let alert = UIAlertController(
                title: "Download \(language.name) speech?",
                message: "It's a \(size) download, one time. You're on cellular or in Low Data Mode.",
                preferredStyle: .alert)
            alert.addAction(UIAlertAction(title: "Wait for Wi-Fi", style: .cancel) { _ in answer.resume(returning: false) })
            alert.addAction(UIAlertAction(title: "Download now", style: .default) { _ in answer.resume(returning: true) })
            top.present(alert, animated: true)
        }
    }
}
