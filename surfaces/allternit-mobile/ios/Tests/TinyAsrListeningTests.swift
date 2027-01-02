import XCTest
@testable import Allternit

/// TinyASR listening: language rule, recognizer order, live text, unpacking.
final class TinyAsrListeningTests: XCTestCase {
    private func code(_ tag: String, picked: Bool) -> String? { RecognitionLanguage(tag, picked: picked).code }

    func testLanguageRule() {
        XCTAssertEqual(code("en-US", picked: true), "en")
        XCTAssertEqual(RecognitionLanguage("pt-BR", picked: true).packId, "en-es-it-pt")
        // A variant only when the person picked it.
        XCTAssertEqual(code("ar-EG", picked: false), "ar")
        XCTAssertEqual(code("ar_eg", picked: true), "ar-EG")
        XCTAssertEqual(code("zh-Hant-TW", picked: false), "zh-Hant")
        XCTAssertEqual(code("zh-TW", picked: false), "zh-Hant")
        XCTAssertEqual(code("sr-Latn-RS", picked: false), "sr_latn")
        XCTAssertEqual(RecognitionLanguage("nb-NO", picked: false).packId, "nl-sv-no-da-is-af")
        // No pack: never another language. Bare Kurdish is two languages.
        for tag in ["so-SO", "om", "ku-TR", "eng-x"] {
            XCTAssertNil(code(tag, picked: false), tag)
            XCTAssertNil(RecognitionLanguage(tag, picked: true).packId, tag)
        }
    }

    // MARK: Order

    private final class Fake: NativeSegmentTranscriber, @unchecked Sendable {
        let isReady: Bool
        let text: String?
        init(_ text: String?, ready: Bool = true) { self.text = text; isReady = ready }
        func transcribe(_ samples: [Float]) throws -> String {
            guard let text else { throw AppleSpeechError.timeout }
            return text
        }
    }
    private final class FakeMoonshine: LocalRecognizer {
        func transcribe(_ samples: [Float]) -> String { "moonshine" }
    }

    func testTinyAsrTakesOverWhenThePackArrives() {
        var installed = false
        let recognizer = PackFirstRecognizer(
            language: .init("en-US", picked: true), allowsApple: true,
            tinyAsr: { _ in installed ? Fake("tinyasr") : nil }, apple: { _ in Fake("apple") }, moonshine: { FakeMoonshine() })
        recognizer.prepare()
        XCTAssertEqual(recognizer.transcribe([0]), "apple")
        installed = true
        XCTAssertEqual(recognizer.transcribe([0]), "tinyasr")
    }

    func testOnlyAllternitNeverUsesApple() {
        let recognizer = PackFirstRecognizer(
            language: .init("en-US", picked: true), allowsApple: false, tinyAsr: { _ in nil },
            apple: { _ in XCTFail("Apple's recognizer was made"); return nil }, moonshine: { FakeMoonshine() })
        XCTAssertEqual(recognizer.transcribe([0]), "moonshine")
    }

    func testFailuresMoveToTheNextRecognizer() {
        let recognizer = PackFirstRecognizer(
            language: .init("en-US", picked: true), allowsApple: true, tinyAsr: { _ in Fake(nil) },
            apple: { _ in Fake(nil) }, moonshine: { FakeMoonshine() })
        XCTAssertEqual(recognizer.transcribe([0]), "moonshine")
    }

    func testAnotherLanguageIsNeverHeardAsEnglish() {
        let recognizer = PackFirstRecognizer(
            language: .init("en-US", picked: true), allowsApple: true,
            tinyAsr: { $0.code == "en" ? Fake("tinyasr") : nil }, apple: { _ in nil }, moonshine: { FakeMoonshine() })
        XCTAssertEqual(recognizer.transcribe([0]), "tinyasr")
        recognizer.setLanguage("so-SO")
        XCTAssertEqual(recognizer.transcribe([0]), "")
        XCTAssertEqual(recognizer.takeProblem()?.contains("doesn't work on this iPhone yet"), true)
        XCTAssertNil(recognizer.takeProblem())
    }

    // MARK: Live text

    func testLiveTextFollowsTheEvents() throws {
        var text = TinyAsrText()
        func apply(_ json: String) throws { text.apply(try JSONDecoder().decode([TinyAsrEvent].self, from: Data(json.utf8))) }
        try apply(#"[{"type":"partial","open":[{"text":"Hello,","start":0,"end":0.4}],"tail":[{"text":"wor","start":0.5,"end":0.6}]}]"#)
        XCTAssertEqual(text.text, "Hello, wor")
        try apply(#"[{"type":"commit","words":[{"text":"Hello,","start":0,"end":0.4},{"text":"world","start":0.5,"end":0.9}]},{"type":"partial","open":[],"tail":[]},{"type":"eou","at":1.2,"p":0.9}]"#)
        XCTAssertEqual(text.text, "Hello, world")
        try apply(#"[{"type":"partial","open":[{"text":"!","start":1,"end":1.1,"join":true}],"tail":[]}]"#)
        XCTAssertEqual(text.text, "Hello, world!")
        XCTAssertEqual(text.committed, "Hello, world")
    }

    // MARK: Files

    func testGunzip() throws {
        let gz = try XCTUnwrap(Data(base64Encoded: "H4sIAAAAAAAC/+3BsQ0AAAgDoFub6Nr/R29wBxIAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA+tnNifw9GY64KAA=="))
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let source = folder.appendingPathComponent("a.gz"), target = folder.appendingPathComponent("a")
        try gz.write(to: source)
        try TinyAsrPack.gunzip(source, to: target)
        XCTAssertEqual(try Data(contentsOf: target), Data(repeating: 97, count: 700_000) + Data("end".utf8))
        // Cut off: an error, not a short file that looks whole.
        try gz.dropLast(20).write(to: source)
        XCTAssertThrowsError(try TinyAsrPack.gunzip(source, to: target))
    }

    /// Removing one pack leaves the others and, until the last one, the shared base files.
    func testRemovingAPackKeepsWhatOthersNeed() throws {
        typealias Catalog = SpeechCatalog.TinyAsr
        let fm = FileManager.default
        let root = fm.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? fm.removeItem(at: root) }
        func put(_ name: String, _ files: [Catalog.ModelFile], bytes: Int) throws {
            let folder = root.appendingPathComponent(name)
            try fm.createDirectory(at: folder, withIntermediateDirectories: true)
            for file in files { try Data(count: bytes).write(to: folder.appendingPathComponent(file.file)) }
            try Data(files.map(\.sha256).joined(separator: "\n").utf8).write(to: folder.appendingPathComponent(".ready"))
        }
        try put("tinyasr-base", Catalog.base, bytes: 10)
        for id in ["en-es-it-pt", "fr-de"] {
            try put("tinyasr-\(id)", [XCTUnwrap(Catalog.packs.first { $0.id == id }).model], bytes: 1000)
        }
        XCTAssertEqual(TinyAsrPack.bytesFreed("en-es-it-pt", root: root), 1000)
        try TinyAsrPack.unmark("en-es-it-pt", root: root)
        XCTAssertNil(TinyAsrPack.paths(.init("es", picked: true), root: root))
        try TinyAsrPack.delete("en-es-it-pt", keepBase: false, root: root)
        XCTAssertFalse(fm.fileExists(atPath: root.appendingPathComponent("tinyasr-en-es-it-pt").path))
        XCTAssertNotNil(TinyAsrPack.paths(.init("fr", picked: true), root: root))

        XCTAssertEqual(TinyAsrPack.bytesFreed("fr-de", keepBase: true, root: root), 1000)
        XCTAssertEqual(TinyAsrPack.bytesFreed("fr-de", root: root), 1010)
        try TinyAsrPack.unmark("fr-de", root: root)
        try TinyAsrPack.delete("fr-de", keepBase: false, root: root)
        XCTAssertEqual(try fm.contentsOfDirectory(atPath: root.path), [])
    }

    /// The switch reads the bundled catalog; without it the app would stay on Moonshine for good.
    func testCatalogIsBundled() {
        XCTAssertNotNil(LightListening.selection(catalog: Bundle.main.url(forResource: "catalog", withExtension: "json")))
    }

    /// The dictation line draws what the web draws (speaker-style.ts, dictationStops).
    func testDictationLineMatchesTheWeb() {
        func stops(_ palette: RingPalette, _ bot: String?, dark: Bool) -> [String]? {
            DictationLine.stops(palette: palette, botHex: bot, dark: dark)?.map { $0.lowercased() }
        }
        for bot in [nil, "#6B6B68", "#B08D6E"] { XCTAssertNil(stops(.bot, bot, dark: true)) }
        XCTAssertEqual(stops(.spectrum, "#3b82f6", dark: false), RingPalette.spectrum.hexes)
        // Printed by the web function.
        XCTAssertEqual(stops(.graphite, nil, dark: true), ["#5a5a5e", "#8c8e94", "#5d5e60", "#5a5a5e"])
        XCTAssertEqual(stops(.bot, "#ffcc11", dark: false), ["#d6ab0e", "#b8b811", "#b38f0c", "#d6ab0e"])
        XCTAssertEqual(stops(.bot, "#ffcc11", dark: true), ["#ffcc11", "#ffff17", "#b38f0c", "#ffcc11"])
    }
}
