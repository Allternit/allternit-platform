import ImageIO
import UIKit
import XCTest
@testable import Allternit

@MainActor
final class LookTests: XCTestCase {
    private let photo = "3f1c9a52-8b0e-4f1d-9c3a-2a7d5e6b4c10"

    /// The contract file itself (cmd/allternit-cloud-api/contracts), read from the checkout.
    private func fixture() throws -> Data {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<5 { url.deleteLastPathComponent() }
        return try Data(contentsOf: url.appendingPathComponent("cmd/allternit-cloud-api/contracts/look.example.json"))
    }

    private func store() throws -> (LookStore, UserDefaults) {
        let name = "look-tests-\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: name))
        let root = FileManager.default.temporaryDirectory.appendingPathComponent(name, isDirectory: true)
        addTeardownBlock {
            UserDefaults.standard.removePersistentDomain(forName: name)
            try? FileManager.default.removeItem(at: root)
        }
        return (LookStore(defaults: defaults, files: LookPhotoFiles(root: root)), defaults)
    }

    func testFixtureDecodesResolvesAndGoesBackUnchanged() throws {
        let data = try fixture()
        let doc = try JSONDecoder().decode(LookDoc.self, from: data)
        XCTAssertEqual(doc.rev, 7)
        XCTAssertEqual(doc.photos.map(\.id), [photo])

        let raw = try JSONDecoder().decode(JSONValue.self, from: data)
        XCTAssertEqual(try JSONDecoder().decode(JSONValue.self, from: JSONEncoder().encode(doc)), raw)

        let home = doc.resolve(.view("home"), surface: .home)
        XCTAssertTrue(home.show)
        XCTAssertEqual(home.photo?.id, photo)
        XCTAssertEqual(home.look.logo.style, .ghost)
        XCTAssertNil(home.look.logo.color)
        XCTAssertEqual(home.look.logo.opacity, 90)
        XCTAssertEqual(home.look.greeting, "Good to see you")

        XCTAssertFalse(doc.resolve(.code(nil), surface: .code).show)
        let bot = doc.resolve(.bot("bot_123"), surface: .bot)
        XCTAssertEqual(bot.look.glass[.main], 20)
        XCTAssertEqual(bot.look.glass[.rail], 45)
        XCTAssertEqual(doc.resolve(.group("grp_456"), surface: .group).look.wallpaper.variant, "ascii-kelp")
        XCTAssertEqual(doc.resolve(.project(mode: "chat", id: "prj_789"), surface: .project).look.tune.dim, 30)
    }

    func testUnknownFieldsAndEmptyObjectsSurvive() throws {
        let json = #"{"v":1,"rev":2,"new":{"a":1},"all":{"on":true,"wallpaper":{"kind":"look","variant":"from-2028"},"later":5},"screens":{"bot:a":{"wallpaper":{}},"planet:x":{"b":true}},"photos":[]}"#
        let raw = try JSONDecoder().decode(JSONValue.self, from: Data(json.utf8))
        let doc = LookDoc(raw)
        XCTAssertEqual(JSONValue.object(doc.json), raw)
        // An unknown look draws the default, and is not replaced.
        XCTAssertEqual(doc.resolve(nil, surface: .home).look.wallpaper.variant, "aurora")
        // An empty wallpaper switches the old device key off and is no look of its own.
        XCTAssertEqual(doc.resolve(.bot("a"), surface: .bot, old: OldScreenLook(variant: "night")).look.wallpaper.variant, "aurora")
        XCTAssertEqual(doc.resolve(.bot("b"), surface: .bot, old: OldScreenLook(variant: "night")).look.wallpaper.variant, "night")
    }

    func testAnotherOwnerWipesTheLookAndItsPhotos() throws {
        let (first, defaults) = try store()
        first.setUser(.signedIn("user_a"))
        first.setAll(.on(true))
        try first.files.put(Data([1]), owner: "user_a", id: photo)
        XCTAssertNotNil(first.storedDoc)
        XCTAssertNil(first.files.get(owner: "user_b", id: photo))

        // The next launch, with someone else signed in.
        let second = LookStore(defaults: defaults, files: first.files)
        XCTAssertNil(second.storedDoc)
        second.setUser(.signedIn("user_b"))
        XCTAssertNil(second.storedDoc)
        XCTAssertNil(defaults.data(forKey: LookStore.key))
        XCTAssertNil(second.files.get(owner: "user_a", id: photo))
    }

    func testSignedOutLookPassesOnOnceAndSignOutWipes() throws {
        let (store, defaults) = try store()
        store.setUser(.signedOut)
        store.setAll(.on(true))
        try store.files.put(Data([1]), owner: nil, id: "local-a")
        store.setUser(.signedIn("user_a"))
        XCTAssertEqual(store.stored?.owner, "user_a")
        XCTAssertEqual(store.stored?.hasUnsentSettings, false)
        XCTAssertEqual(store.files.get(owner: "user_a", id: "local-a"), Data([1]))
        store.setUser(.signedOut)
        XCTAssertNil(defaults.data(forKey: LookStore.key))
        XCTAssertNil(store.files.get(owner: "user_a", id: "local-a"))
    }

    func testBothSidesOfAMergeKeepTheirChanges() {
        let base = LookDoc(all: Look())
        var local = base, remote = base
        local.all = LookRules.merge(local.all, LookPatch.dim(40).json)
        remote.all = LookRules.merge(LookRules.merge(remote.all, LookPatch.dim(20).json), LookPatch.blur(9).json)
        remote.rev = 3
        let merged = LookMerge.merge(base: base, local: local, remote: remote)
        XCTAssertEqual(merged.rev, 3)
        XCTAssertEqual(Look(json: merged.all).tune, Look.Tune(blur: 9, dim: 40, light: 60))
    }

    func testAScreenTurnsOnByItselfAndAllOffTurnsItOff() throws {
        let (store, _) = try store()
        store.setUser(.signedIn("user_a"))
        store.setScreen(.view("home"), LookPatch(json: ["on": .bool(true)]))
        XCTAssertTrue(store.resolved(.view("home"), surface: .home).show)
        XCTAssertFalse(store.resolved(nil, surface: .home).show)
        XCTAssertNotNil(store.docOn(oldRaw: "view:home"))
        XCTAssertNil(store.docOn(oldRaw: nil))

        // All screens off removes every screen's `on: true` and keeps its `on: false`.
        store.setAll(.on(true))
        store.setScreenOn(.view("library"), false)
        XCTAssertNil(store.docOn(oldRaw: "view:library"))
        store.setAll(.on(false))
        XCTAssertNil(store.storedDoc?.screen(.view("home")))
        XCTAssertEqual(store.storedDoc?.screen(.view("library"))?["on"], .bool(false))

        // With All screens off, a screen switched off needs no entry.
        store.setScreenOn(.view("home"), false)
        XCTAssertNil(store.storedDoc?.screen(.view("home")))
    }

    func testUndoPutsBackTheLookBeforeItTurnedOn() throws {
        let (store, _) = try store()
        store.setUser(.signedIn("user_a"))
        let screen = store.snapshot(.view("home"))
        store.setScreen(.view("home"), LookPatch(json: ["on": .bool(true), "tune": .object(["dim": .number(40)])]))
        screen()
        XCTAssertNil(store.storedDoc?.screen(.view("home")))

        let everywhere = store.snapshot(nil)
        store.setAll(LookPatch(json: ["on": .bool(true), "tune": .object(["dim": .number(40)])]))
        everywhere()
        XCTAssertFalse(store.resolved(nil, surface: .home).look.on)
        XCTAssertEqual(store.resolved(nil, surface: .home).look.tune.dim, 12)
    }

    func testAnOldBotColourStaysDrawnUnderAPhotoOnAllScreens() throws {
        var look = Look()
        look.wallpaper.kind = .photo
        look.wallpaper.photoId = photo
        let bot = LookDoc(all: look).resolve(.bot("a"), surface: .bot, old: OldScreenLook(color: "#112233"))
        XCTAssertEqual(bot.look.wallpaper.kind, .look)
        XCTAssertEqual(bot.look.wallpaper.baseColor, "#112233")
    }

    func testReadableGlassKeepsMutedTextAtFourPointFive() {
        var look = Look()
        look.glass = LookGlassPreset.glass.values
        for dark in [true, false] {
            let tone = LookTone(avg: 0.4, lo: LookRGB(10, 10, 10), hi: LookRGB(245, 245, 245))
            let frost = LookFrost.make(look, tone: tone, dark: dark)
            XCTAssertGreaterThanOrEqual(LookFrost.mutedContrast(tone, dim: look.tune.dim, dark: dark, alpha: frost.floor), 4.5)
            XCTAssertTrue(frost.held.contains(.main))
            XCTAssertFalse(frost.held.contains(.menus))
        }
    }

    func testPhotoIsMadeSmallWithoutLocation() throws {
        let image = UIGraphicsImageRenderer(size: CGSize(width: 3000, height: 1000), format: {
            let format = UIGraphicsImageRendererFormat()
            format.scale = 1
            return format
        }()).image { context in
            UIColor.red.setFill()
            context.fill(CGRect(x: 0, y: 0, width: 3000, height: 1000))
        }
        let made = try LookPhotoPrep.prepare(XCTUnwrap(image.pngData()))
        XCTAssertEqual(made.w, 2560)
        XCTAssertLessThanOrEqual(made.jpeg.count, LookLimits.photoBytes)
        XCTAssertEqual(Array(made.jpeg.prefix(3)), [0xFF, 0xD8, 0xFF])
        let source = try XCTUnwrap(CGImageSourceCreateWithData(made.jpeg as CFData, nil))
        let info = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any]
        XCTAssertNil(info?[kCGImagePropertyGPSDictionary])
    }
}
