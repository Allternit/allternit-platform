import Foundation

/// What this device keeps: whose look it is, the document, and what it was
/// before the unsaved changes.
struct StoredLook: Codable, Equatable, Sendable {
    /// nil: made while signed out.
    var owner: String?
    var doc: LookDoc
    /// `doc` before this device's unsaved changes: the account's last known
    /// document, or the starting look.
    var base: LookDoc?
    /// Stored photos that left the list and still have to be deleted from the account.
    var drop: [String] = []

    var baseDoc: LookDoc { base ?? LookDoc(nil) }

    /// Whether the account is missing a setting changed here.
    var hasUnsentSettings: Bool {
        var mine = LookMerge.toSend(doc, base: baseDoc)
        var theirs = LookMerge.toSend(baseDoc, base: baseDoc)
        mine.rev = 0
        theirs.rev = 0
        return mine != theirs
    }
}

/// Comparing and merging documents (web look-store.ts; CONTRACT-NOTES rules 3, 5, 7).
/// Works on the JSON, so fields this app does not know merge the same way.
enum LookMerge {
    private static func isPhoto(_ w: LookJSON?) -> Bool { w?["kind"]?.jString == "photo" }
    private static func photoId(_ w: LookJSON?) -> String? { w?["photoId"]?.jString }
    private static func showsDevicePhoto(_ w: LookJSON?) -> Bool { isPhoto(w) && LookPhoto.isDeviceOnly(photoId(w)) }
    /// A drawn look may still remember a photo only this device has; the account is not told.
    private static func withoutDevicePhoto(_ w: LookJSON) -> LookJSON {
        LookPhoto.isDeviceOnly(photoId(w)) ? w.merging(["photoId": .null]) { $1 } : w
    }

    static func mapWallpapers(_ doc: LookDoc, _ change: (LookJSON) -> LookJSON) -> LookDoc {
        var doc = doc
        if let w = doc.all["wallpaper"]?.jObject { doc.all["wallpaper"] = .object(change(w)) }
        doc.screens = doc.screens.mapValues { patch in
            guard let w = patch["wallpaper"]?.jObject else { return patch }
            return patch.merging(["wallpaper": .object(change(w))]) { $1 }
        }
        return doc
    }

    static func photosInUse(_ doc: LookDoc) -> Set<String> {
        let walls = [doc.all["wallpaper"]?.jObject] + doc.screens.values.map { $0["wallpaper"]?.jObject }
        return Set(walls.compactMap { isPhoto($0) ? photoId($0) : nil })
    }

    /// Over the limit, the oldest photos no screen shows leave first.
    static func capPhotos(_ doc: LookDoc) -> LookDoc {
        var extra = doc.photoItems.count - LookLimits.photos
        guard extra > 0 else { return doc }
        let used = photosInUse(doc)
        var gone = Set<String>()
        for photo in byAge(doc.photoItems) where extra > 0 {
            guard let id = photo.at("id")?.jString, !used.contains(id) else { continue }
            gone.insert(id)
            extra -= 1
        }
        var doc = doc
        doc.photoItems = doc.photoItems.filter { !gone.contains($0.at("id")?.jString ?? "") }
        return doc
    }

    /// JSON objects have no order here, so the screens changed on this device stay and others go by name.
    static func capScreens(_ doc: LookDoc, keeping: Set<String>) -> LookDoc {
        let extra = doc.screens.count - LookLimits.screens
        guard extra > 0 else { return doc }
        var doc = doc
        let order = doc.screens.keys.sorted { a, b in
            let (ka, kb) = (keeping.contains(a), keeping.contains(b))
            return ka == kb ? a < b : !ka
        }
        for key in order.prefix(extra) { doc.screens[key] = nil }
        return doc
    }

    private static func byAge(_ items: [JSONValue]) -> [JSONValue] {
        func at(_ item: JSONValue) -> Double { if case .number(let n)? = item.at("addedAt") { return n } else { return 0 } }
        return items.sorted { at($0) < at($1) }
    }

    /// The document as the account may see it: no photo that exists only on
    /// this device, and where such a photo is the wallpaper, the account's
    /// earlier one.
    static func toSend(_ doc: LookDoc, base: LookDoc) -> LookDoc {
        func send(_ w: LookJSON, _ before: LookJSON?) -> LookJSON? {
            if !showsDevicePhoto(w) { return withoutDevicePhoto(w) }
            guard let before, !showsDevicePhoto(before) else { return nil }
            return withoutDevicePhoto(before)
        }
        var out = doc
        let earlier = base.screens
        var screens: [String: LookJSON] = [:]
        for (scope, patch) in doc.screens {
            var next = patch
            if let w = patch["wallpaper"]?.jObject {
                next["wallpaper"] = send(w, earlier[scope]?["wallpaper"]?.jObject).map(JSONValue.object)
            }
            if !next.isEmpty { screens[scope] = next }
        }
        out.screens = screens
        if let w = doc.all["wallpaper"]?.jObject {
            let drawn = w.merging(["kind": .string("look"), "photoId": .null]) { $1 }
            out.all["wallpaper"] = .object(send(w, base.all["wallpaper"]?.jObject) ?? drawn)
        }
        out.photoItems = doc.photoItems.filter { !LookPhoto.isDeviceOnly($0.at("id")?.jString) }
        return out
    }

    /// A wallpaper is one choice, so it is taken whole from one side.
    private static func wallpaper(_ base: LookJSON?, _ local: LookJSON?, _ remote: LookJSON?) -> LookJSON? {
        if local == base { return remote }
        if showsDevicePhoto(local) || remote == base { return local }
        return local.map(withoutDevicePhoto) == base ? remote : local
    }

    private static func fields(_ base: LookJSON, _ local: LookJSON, _ remote: LookJSON) -> LookJSON {
        var out: LookJSON = [:]
        for key in Set(remote.keys).union(local.keys) {
            let (b, l, r) = (base[key], local[key], remote[key])
            if key == "wallpaper" {
                out[key] = wallpaper(b?.jObject, l?.jObject, r?.jObject).map(JSONValue.object)
            } else if l?.jObject != nil || r?.jObject != nil {
                let group = fields(b?.jObject ?? [:], l?.jObject ?? [:], r?.jObject ?? [:])
                if !group.isEmpty { out[key] = .object(group) }
            } else {
                out[key] = r == b || l != b ? l : r
            }
        }
        return out
    }

    /// Two documents that both started from `base`. Each setting takes whichever
    /// side changed it; when both did, this device wins. A Reset here clears the
    /// whole screen. A photo stays while the result still shows it. `base` lists
    /// a device-only photo only when the look came from before signing in; the
    /// account's look then replaces it.
    static func merge(base: LookDoc, local: LookDoc, remote: LookDoc) -> LookDoc {
        var merged = remote
        // Top-level fields a newer app added.
        let known: Set<String> = ["v", "rev", "all", "screens", "photos"]
        let extra = fields(base.json.filter { !known.contains($0.key) }, local.json.filter { !known.contains($0.key) },
                           remote.json.filter { !known.contains($0.key) })
        merged = LookDoc(.object(remote.json.filter { known.contains($0.key) }.merging(extra) { $1 }))
        merged.all = fields(base.all, local.all, remote.all)

        let (bases, mines, theirs) = (base.screens, local.screens, remote.screens)
        var screens: [String: LookJSON] = [:]
        var changed = Set<String>()
        for scope in Set(theirs.keys).union(mines.keys) {
            let (b, l, r) = (bases[scope], mines[scope], theirs[scope])
            let mine = l != b
            let patch: LookJSON
            if mine, let l, !LookRules.hasOwnLook(l) {
                patch = l
            } else {
                patch = fields(b ?? [:], l ?? [:], r ?? [:])
            }
            guard !patch.isEmpty else { continue }
            screens[scope] = patch
            if mine { changed.insert(scope) }
        }
        merged.screens = screens

        let used = photosInUse(merged)
        let (inBase, inLocal, inRemote) = (Set(base.photoIds), Set(local.photoIds), Set(remote.photoIds))
        func idOf(_ item: JSONValue) -> String { item.at("id")?.jString ?? "" }
        let kept = remote.photoItems.filter { item in
            let id = idOf(item)
            return inLocal.contains(id) || !inBase.contains(id) || used.contains(id)
        }
        let added = local.photoItems.filter { item in
            let id = idOf(item)
            if inRemote.contains(id) { return false }
            return !inBase.contains(id) || (LookPhoto.isDeviceOnly(id) && used.contains(id))
        }
        merged.photoItems = byAge(kept + added)
        return capScreens(capPhotos(merged), keeping: changed)
    }
}
