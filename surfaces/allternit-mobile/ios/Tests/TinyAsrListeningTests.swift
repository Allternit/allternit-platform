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

    /// The switch reads the bundled catalog; without it the app would stay on Moonshine for good.
    func testCatalogIsBundled() {
        XCTAssertNotNil(LightListening.selection(catalog: Bundle.main.url(forResource: "catalog", withExtension: "json")))
    }
}
