import ClerkKit
import Combine
import Foundation

/// The Look document on this device, live in every screen. `LookSync` copies it
/// to the account.
///
/// Who a look belongs to (web look-store.ts, CONTRACT-NOTES rule 6):
/// - Until the signed-in person is known, no stored look is shown; screens use
///   the old device settings.
/// - A look that belongs to someone else is wiped, photos included, before
///   anything reads it. Signing out does the same.
/// - A look made while signed out passes to the next person who signs in on
///   this device. If their account already has a look, the account's wins.
///
/// The old settings keys are read, never written or deleted here.
@MainActor
final class LookStore: ObservableObject {
    enum User: Equatable { case unknown, signedOut, signedIn(String) }

    static let shared: LookStore = {
        let store = LookStore(defaults: .standard, files: .standard)
        store.onOwner = { BotLookStore.shared.ownerChanged(to: $0) }
        store.onChange = { StageBackdropStore.shared.lookChanged() }
        store.followAccount()
        return store
    }()

    static let key = StageBackdropStore.prefix + "appearance.look"

    let files: LookPhotoFiles
    private let defaults: UserDefaults
    private var current: StoredLook?
    private(set) var user: User = .unknown
    /// Called after a change made here, not for one from the account.
    var onEdit: (@MainActor () -> Void)?
    /// Called with the new owner (nil: nobody), for what else is kept per person.
    private var onOwner: (@MainActor (String?) -> Void)?
    /// Called with `objectWillChange`, for the older background store.
    private var onChange: (@MainActor () -> Void)?
    /// Called after that; LookSync starts over.
    var onUserChange: (@MainActor () -> Void)?
    private var accountWatch: AnyCancellable?
    /// Old setting name to shared id, where the two differ (Code, Code and Design projects).
    private var aliases: [String: String] = [:]

    init(defaults: UserDefaults, files: LookPhotoFiles) {
        self.defaults = defaults
        self.files = files
    }

    // MARK: Who is signed in

    private func followAccount() {
        // Nothing observes this store yet, so the first answer needs no notice.
        if let next = Self.accountUser() { setUser(next, notify: false) }
        accountWatch = AuthManager.shared.objectWillChange
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in self?.checkAccount() }
    }

    /// Reads the account again (also called when the app comes forward).
    func checkAccount() {
        if let next = Self.accountUser() { setUser(next) }
    }

    /// nil while it cannot be told: Clerk still loading, or a session the
    /// server refused. Neither is a sign-out, so nothing is wiped for them.
    private static func accountUser() -> User? {
        let auth = AuthManager.shared
        if SampleWorkspace.isEnabled { return .signedIn(SampleWorkspace.userId) }
        if auth.isSignedIn { return auth.currentUserId.map(User.signedIn) }
        if auth.expiredSessionId != nil { return nil }
        guard auth.isClerkConfigured else { return .signedOut }
        return Clerk.shared.isLoaded && Clerk.shared.session == nil ? .signedOut : nil
    }

    /// Says who is signed in. Runs the owner check before any reader sees the look.
    func setUser(_ next: User, notify: Bool = true) {
        guard next != user else { return }
        if notify { willChange() }
        user = next
        guard next != .unknown else { return }
        read()
        let owner = ownerId
        var adopt = false
        if var stored = current, stored.owner == nil, owner != nil {
            adopt = true
            // The look as it is now is the starting point, so signing in uploads nothing.
            stored.owner = owner
            stored.doc.rev = 0
            stored.base = stored.doc
            stored.drop = []
            save(stored)
        } else if current == nil ? defaults.data(forKey: Self.key) != nil : current?.owner != owner {
            wipe()
        }
        files.keepOnly(owner: owner, adopt: adopt)
        onOwner?(owner)
        onUserChange?()
    }

    var ownerId: String? { if case .signedIn(let id) = user { return id } else { return nil } }

    // MARK: Reading

    /// This person's stored look, or nil while they have none (or are not known yet).
    var stored: StoredLook? {
        guard user != .unknown, let current, current.owner == ownerId else { return nil }
        return current
    }
    /// nil while the person never changed anything.
    var storedDoc: LookDoc? { stored?.doc }
    /// The document to show in the panel: the stored one, or the old settings read as one.
    var doc: LookDoc { storedDoc ?? LookDoc(all: importOld()) }

    /// The look of one screen. `botStage` is `botProfile.stage` for a bot screen.
    func resolved(_ scope: LookScope?, surface: LookSurface, botStage: BotStage? = nil) -> ResolvedLook {
        if let scope, scope.raw != scope.oldRaw, aliases[scope.oldRaw] != scope.raw {
            aliases[scope.oldRaw] = scope.raw
            // Views that draw the old background ask by the old name; not while a view is updating.
            Task { @MainActor [weak self] in self?.onChange?() }
        }
        return doc.resolve(scope, surface: surface, botStage: botStage, old: scope.map { oldLook($0) } ?? OldScreenLook())
    }

    /// The stored document while Look is on for the screen with this old name
    /// (nil: All screens), else nil: the views' own backgrounds then ignore it
    /// and draw from the old settings, as before Look.
    func docOn(oldRaw: String?) -> LookDoc? {
        guard let doc = storedDoc, doc.isOn(oldRaw: oldRaw.map { aliases[$0] ?? $0 }) else { return nil }
        return doc
    }

    /// The saved wallpaper of that screen while Look is on for it.
    func wallpaperOn(oldRaw: String) -> LookJSON? {
        docOn(oldRaw: oldRaw)?.wallpaper(oldRaw: aliases[oldRaw] ?? oldRaw)
    }

    // MARK: Changing it

    /// Changes All screens. Only the given fields change.
    func setAll(_ patch: LookPatch) {
        edit { doc in
            doc.all = LookRules.merge(doc.all, patch.json)
            guard patch.json["on"]?.jBool == false else { return }
            // Off everywhere: screens turned on by themselves go off too.
            var screens = doc.screens
            for (key, screen) in screens where screen["on"]?.jBool == true {
                var rest = screen
                rest["on"] = nil
                screens[key] = rest.isEmpty ? nil : rest
            }
            doc.screens = screens
        }
    }

    /// The switch for one screen. Its other choices are kept.
    func setScreenOn(_ scope: LookScope, _ on: Bool) {
        edit { doc in
            var next = doc.screens[scope.raw] ?? [:]
            // Off needs saying only while All screens is on.
            next["on"] = on || doc.all["on"]?.jBool == true ? JSONValue.bool(on) : nil
            doc.screens[scope.raw] = next.isEmpty ? nil : next
        }
    }

    /// Remembers the look as it is now. The result puts it back: one screen's
    /// entry, or with nil All screens and every screen's entry. Photos stay.
    func snapshot(_ scope: LookScope?) -> @MainActor () -> Void {
        let before = doc
        let owner = user
        return { [weak self] in
            guard let self, self.user == owner else { return }
            self.edit { doc in
                if let scope {
                    doc.screens[scope.raw] = before.screens[scope.raw]
                } else {
                    doc.all = before.all
                    doc.screens = before.screens
                }
            }
        }
    }

    /// Back to the defaults (Look off) for All screens. Photos and screens with their own look stay.
    func resetAll() {
        edit { $0.all = LookRules.merge($0.all, Look().json) }
    }

    /// Changes one screen. For a bot, a drawn look and its colour live only in
    /// `botProfile.stage` (`BotLookStore.save`): `.drawn` here just takes the
    /// bot's own photo off.
    func setScreen(_ scope: LookScope, _ patch: LookPatch) {
        let old = oldLook(scope)
        edit { doc in
            let before = doc.screens[scope.raw] ?? [:]
            var next = LookRules.merge(before, patch.json)
            if let change = patch.json["wallpaper"]?.jObject {
                if change.isEmpty {
                    next["wallpaper"] = .object([:])
                } else {
                    // Saved whole, so a later change to All screens cannot alter half of it.
                    let shown = doc.resolve(scope, surface: .other, old: old).look.json["wallpaper"]?.jObject ?? [:]
                    let whole = shown.merging(change) { $1 }
                    if !scope.isBot {
                        next["wallpaper"] = .object(whole)
                    } else if whole["kind"]?.jString == "photo", let id = whole["photoId"] {
                        next["wallpaper"] = .object(["kind": .string("photo"), "photoId": id])
                    } else {
                        next["wallpaper"] = .object([:])
                    }
                }
            }
            doc.screens[scope.raw] = next
        }
    }

    /// This screen follows All screens again, even over an old device key. For
    /// a bot use `BotLookStore.save(bot:look: nil)`, which calls this too.
    func resetScreen(_ scope: LookScope) {
        edit { $0.screens[scope.raw] = LookRules.followAllScreens }
    }

    /// Shrinks a picked photo and adds it to the list. Does not select it. Over
    /// the limit, the oldest photo no screen shows leaves the list.
    func addPhoto(_ data: Data, name: String) async throws -> LookPhoto {
        let owner = user
        guard owner != .unknown else { throw LookPhotoError(message: "Your account is still loading. Try again.") }
        let made = try await Task.detached(priority: .userInitiated) { try LookPhotoPrep.prepare(data) }.value
        guard user == owner else { throw LookPhotoError(message: "The account changed. Add the photo again.") }
        let photo = LookPhoto(id: LookPhoto.devicePrefix + UUID().uuidString.lowercased(), name: String(name.prefix(200)),
                              w: made.w, h: made.h, tone: made.tone, addedAt: (Date().timeIntervalSince1970 * 1000).rounded())
        do {
            try files.put(made.jpeg, owner: ownerId, id: photo.id)
        } catch {
            throw LookPhotoError(message: "This photo could not be saved. Free up some space and try again.")
        }
        edit { $0.photoItems.append(photo.json) }
        guard storedDoc?.photoIds.contains(photo.id) == true else {
            files.delete(owner: ownerId, ids: [photo.id])
            throw LookPhotoError(message: "Your screens use all \(LookLimits.photos) photos. Remove one first.")
        }
        return photo
    }

    /// Removes a photo everywhere. Screens that showed it go back to a drawn look.
    func removePhoto(_ id: String) {
        edit { doc in
            doc = LookMerge.mapWallpapers(doc) { w in
                w["photoId"]?.jString == id ? w.merging(["kind": .string("look"), "photoId": .null]) { $1 } : w
            }
            doc.photoItems.removeAll { $0.at("id")?.jString == id }
        }
    }

    /// Does nothing until the person is known. The first change starts from the old device settings.
    private func edit(_ change: (inout LookDoc) -> Void) {
        guard user != .unknown else { return }
        var next = stored ?? StoredLook(owner: ownerId, doc: doc, base: nil)
        let before = next.doc
        change(&next.doc)
        let changed = Set(next.doc.screens.filter { before.screens[$0.key] != $0.value }.keys)
        next.doc = LookMerge.capScreens(LookMerge.capPhotos(next.doc), keeping: changed)
        guard next.doc != before else { return }
        next.base = next.base ?? before
        commit(next)
        onEdit?()
    }

    // MARK: From the account (LookSync)

    /// Takes the account's document. `against` is what this device last sent or saw.
    func applyAccount(_ remote: LookDoc?, against: LookDoc? = nil) {
        guard let remote else {
            // The account has no look. Keep this one, ready to be its first.
            guard var next = stored else { return }
            var base = next.baseDoc
            base.rev = 0
            next.doc.rev = 0
            next.base = base
            if next != stored { commit(next) }
            return
        }
        guard let owner = ownerId else { return }
        let mine = stored
        let doc = mine.map { LookMerge.merge(base: against ?? $0.baseDoc, local: $0.doc, remote: remote) } ?? remote
        if let mine, doc == mine.doc, remote == mine.base { return }
        commit(StoredLook(owner: owner, doc: doc, base: remote, drop: mine?.drop ?? []))
    }

    /// A stored photo was deleted from the account.
    func forgetDropped(_ id: String) {
        guard var next = stored else { return }
        next.drop.removeAll { $0 == id }
        commit(next)
    }

    /// An uploaded photo gets the account's id. False when it was removed meanwhile.
    func photoUploaded(_ from: String, as to: String) -> Bool {
        guard var next = stored, next.doc.photoIds.contains(from) else { return false }
        files.rename(owner: ownerId, from: from, to: to)
        next.doc.photoItems = next.doc.photoItems.map { item in
            guard item.at("id")?.jString == from, let fields = item.jObject else { return item }
            return .object(fields.merging(["id": .string(to)]) { $1 })
        }
        next.doc = LookMerge.mapWallpapers(next.doc) { w in
            w["photoId"]?.jString == from ? w.merging(["photoId": .string(to)]) { $1 } : w
        }
        commit(next)
        return true
    }

    // MARK: Storage

    private func willChange() {
        objectWillChange.send()
        onChange?()
    }

    private func read() {
        current = defaults.data(forKey: Self.key).flatMap { try? JSONDecoder().decode(StoredLook.self, from: $0) }
    }

    /// Saves, tells every reader, and drops the local bytes of photos that left the list.
    private func commit(_ next: StoredLook) {
        willChange()
        var next = next
        let kept = Set(next.doc.photoIds)
        let gone = (current?.doc.photoIds ?? []).filter { !kept.contains($0) }
        for id in gone where !LookPhoto.isDeviceOnly(id) && !next.drop.contains(id) { next.drop.append(id) }
        next.drop.removeAll { kept.contains($0) }
        files.delete(owner: next.owner, ids: gone)
        save(next)
    }

    private func save(_ next: StoredLook) {
        current = next
        if let data = try? JSONEncoder().encode(next) { defaults.set(data, forKey: Self.key) }
    }

    private func wipe() {
        current = nil
        defaults.removeObject(forKey: Self.key)
        files.clear()
    }

    // MARK: Old settings

    /// This screen's old device setting.
    func oldLook(_ scope: LookScope) -> OldScreenLook {
        func read(_ key: String) -> String? { defaults.string(forKey: StageBackdropStore.prefix + key) }
        return OldScreenLook(
            variant: read("appearance.stageBackground.for." + scope.oldRaw),
            color: scope.isBot ? read("appearance.stageColor.for." + scope.oldRaw).flatMap(BotAccentPalette.normalize) : nil)
    }

    /// "All screens" built from the old device settings. Stays off: nothing
    /// changes until the person turns it on.
    private func importOld() -> Look {
        func value(_ key: String) -> JSONValue? {
            switch defaults.object(forKey: StageBackdropStore.prefix + key) {
            case let text as String: return .string(text)
            case let number as NSNumber: return .number(number.doubleValue)
            default: return nil
            }
        }
        var art: LookJSON = [:]
        for key in ["motion", "colour", "chars", "charSize", "density", "veil"] { art[key] = value("appearance.background.\(key)") }
        // Only a saved "off" is kept; Code was simply off until chosen.
        var surfaces: LookJSON = [:]
        for s in BackdropSurface.allCases {
            if defaults.object(forKey: StageBackdropStore.prefix + StageBackdropStore.surfaceKey(s)) as? Bool == false {
                surfaces[s.rawValue] = .bool(false)
            }
        }
        var json: LookJSON = ["art": .object(art), "surfaces": .object(surfaces)]
        if let variant = value(StageBackdropStore.variantKey) { json["wallpaper"] = .object(["variant": variant]) }
        return Look(json: json)
    }
}
