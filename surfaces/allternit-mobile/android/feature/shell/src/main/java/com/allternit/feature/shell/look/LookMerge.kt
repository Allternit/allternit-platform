package com.allternit.feature.shell.look

import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

/** Comparing and merging Look documents (allternit-ai look-store.ts). Pure. */

private fun JsonObject.word(key: String): String? = (this[key] as? JsonPrimitive)?.takeIf { it.isString }?.content
private val JsonObject.wallpaper: JsonObject? get() = this["wallpaper"] as? JsonObject
private fun JsonObject.withKey(key: String, value: JsonElement) = JsonObject(this + (key to value))

/** The photo a wallpaper shows, or null while it is a drawn look. */
private fun JsonObject.shownPhoto(): String? = if (word("kind") == "photo") word("photoId") else null
private fun showsDevicePhoto(w: JsonObject?): Boolean = isDevicePhoto(w?.shownPhoto())
/** A drawn look may still remember a photo only this phone has; the account is not told. */
private fun withoutDevicePhoto(w: JsonObject): JsonObject = if (isDevicePhoto(w.word("photoId"))) w.withKey("photoId", JsonNull) else w

private fun LookDoc.mapWallpapers(change: (JsonObject) -> JsonObject): LookDoc {
    fun JsonObject.changed() = wallpaper?.let { withKey("wallpaper", change(it)) } ?: this
    return copy(all = all.changed(), screens = screens.mapValues { it.value.changed() })
}

private fun LookDoc.photosInUse(): Set<String> = (screens.values + all).mapNotNull { it.wallpaper?.shownPhoto() }.toSet()

/** Photos oldest first and within the limits: the oldest ones no screen shows leave first; of screens, the latest stay. */
internal fun LookDoc.capped(): LookDoc {
    val recent = if (screens.size <= LookLimits.SCREENS) screens else screens.entries.drop(screens.size - LookLimits.SCREENS).associate { it.key to it.value }
    val sorted = copy(screens = recent, photos = photos.sortedBy { it.addedAt })
    var extra = photos.size - LookLimits.PHOTOS
    if (extra <= 0) return sorted
    val used = sorted.photosInUse()
    val kept = sorted.photos.filter { it.photoId in used || extra-- <= 0 }
    return sorted.copy(photos = kept.takeLast(LookLimits.PHOTOS))
}

/** Every use of photo [from] becomes [to]. */
internal fun LookDoc.withPhotoId(from: String, to: String): LookDoc =
    copy(photos = photos.map { if (it.photoId == from) it.withKey("id", JsonPrimitive(to)) else it })
        .mapWallpapers { if (it.word("photoId") == from) it.withKey("photoId", JsonPrimitive(to)) else it }

/** The photo is gone. Screens that showed it go back to a drawn look. */
internal fun LookDoc.withoutPhoto(id: String): LookDoc =
    copy(photos = photos.filter { it.photoId != id })
        .mapWallpapers { if (it.word("photoId") == id) JsonObject(it + mapOf("kind" to JsonPrimitive("look"), "photoId" to JsonNull)) else it }

/**
 * The document as the account may see it: no photo that exists only on this phone, and where such
 * a photo is the wallpaper, the account's earlier one.
 */
internal fun lookToSend(doc: LookDoc, base: LookDoc): LookDoc {
    fun send(w: JsonObject, before: JsonObject?): JsonObject? = when {
        !showsDevicePhoto(w) -> withoutDevicePhoto(w)
        before != null && !showsDevicePhoto(before) -> withoutDevicePhoto(before)
        else -> null
    }
    val screens = LinkedHashMap<String, JsonObject>()
    for ((scope, patch) in doc.screens) {
        val own = patch.wallpaper
        val sent = own?.let { send(it, base.screens[scope]?.wallpaper) }
        when {
            own == null -> screens[scope] = patch
            sent != null -> screens[scope] = patch.withKey("wallpaper", sent)
            patch.size > 1 -> screens[scope] = JsonObject(patch - "wallpaper")
        }
    }
    val mine = doc.all.wallpaper ?: EMPTY
    val all = send(mine, base.all.wallpaper) ?: JsonObject(mine + mapOf("kind" to JsonPrimitive("look"), "photoId" to JsonNull))
    return doc.copy(all = doc.all.withKey("wallpaper", all), screens = screens, photos = doc.photos.filter { !isDevicePhoto(it.photoId) })
}

/** A wallpaper is one choice, so it is taken whole from one side. */
private fun mergeWallpaper(base: JsonObject?, local: JsonObject?, remote: JsonObject?): JsonObject? = when {
    same(local, base) -> remote
    showsDevicePhoto(local) || same(remote, base) -> local
    same(local?.let(::withoutDevicePhoto), base) -> remote
    else -> local
}

private fun mergeFields(base: JsonObject, local: JsonObject, remote: JsonObject): JsonObject {
    val out = LinkedHashMap<String, JsonElement>()
    for (key in remote.keys + local.keys) {
        val b = base[key]
        val l = local[key]
        val r = remote[key]
        val winner = if (same(r, b) || !same(l, b)) l else r
        val value: JsonElement? = when {
            key == "wallpaper" -> mergeWallpaper(b as? JsonObject, l as? JsonObject, r as? JsonObject)
            l is JsonObject || r is JsonObject -> {
                val group = mergeFields(b as? JsonObject ?: EMPTY, l as? JsonObject ?: EMPTY, r as? JsonObject ?: EMPTY)
                // Settings that all left take their group along, unless the side that counts keeps it empty.
                if (group.isNotEmpty()) group else (winner as? JsonObject)?.takeIf { it.isEmpty() }
            }
            else -> winner
        }
        if (value != null) out[key] = value
    }
    return JsonObject(out)
}

/**
 * Two documents that both started from [base]. Each setting takes whichever side changed it; when
 * both did, this phone wins. A Reset here clears the whole screen. A photo stays while the result
 * still shows it. [base] lists a device-only photo only when the look came from before signing in;
 * the account's look then replaces it.
 */
internal fun mergeLookDocs(base: LookDoc, local: LookDoc, remote: LookDoc): LookDoc {
    val changed = LinkedHashMap<String, JsonObject>()
    val rest = LinkedHashMap<String, JsonObject>()
    for (scope in remote.screens.keys + local.screens.keys) {
        val b = base.screens[scope]
        val l = local.screens[scope]
        val r = remote.screens[scope]
        val mine = !same(l, b)
        val patch = if (mine && l != null && !hasOwnLook(l)) l else mergeFields(b ?: EMPTY, l ?: EMPTY, r ?: EMPTY)
        val target = if (mine) changed else rest
        if (patch.isNotEmpty()) target[scope] = patch
    }
    // This phone's latest screens go last: over the limit, the first ones drop.
    val merged = LookDoc(
        rev = remote.rev,
        all = mergePatch(DEFAULT_ALL, mergeFields(base.all, local.all, remote.all)),
        screens = rest + changed,
        extra = mergeFields(JsonObject(base.extra), JsonObject(local.extra), JsonObject(remote.extra)),
    )
    val used = merged.photosInUse()
    fun LookDoc.has(id: String?) = photos.any { it.photoId == id }
    val photos = remote.photos.filter { local.has(it.photoId) || !base.has(it.photoId) || it.photoId in used } +
        local.photos.filter { !remote.has(it.photoId) && (!base.has(it.photoId) || (isDevicePhoto(it.photoId) && it.photoId in used)) }
    return merged.copy(photos = photos).capped()
}

/**
 * What this phone holds. [base] is what [doc] was before the unsaved changes here: the account's
 * last known document, or the starting look. [drop] lists stored photos that left the list and
 * still have to be deleted from the account.
 */
internal data class StoredLook(val owner: String?, val doc: LookDoc, val base: LookDoc? = null, val drop: List<String> = emptyList()) {
    val before: LookDoc get() = base ?: LookDoc.Default

    /** Whether the account is missing a setting changed here. */
    val hasUnsentSettings: Boolean get() = !lookToSend(doc, before).sameAs(lookToSend(before, before))

    fun toJson(): JsonObject = JsonObject(
        mapOf(
            "owner" to (owner?.let { JsonPrimitive(it) } ?: JsonNull),
            "doc" to doc.toJson(),
            "base" to (base?.toJson() ?: JsonNull),
            "drop" to JsonArray(drop.map { JsonPrimitive(it) }),
        ),
    )

    companion object {
        /** Null when this is not a stored look; the owner check then removes it. */
        fun from(input: JsonElement?): StoredLook? {
            val raw = input as? JsonObject ?: return null
            val owner = raw["owner"] as? JsonPrimitive ?: return null
            if (owner !is JsonNull && !owner.isString) return null
            return StoredLook(
                owner = if (owner is JsonNull) null else owner.content,
                doc = LookDoc.from(raw["doc"]),
                base = (raw["base"] as? JsonObject)?.let { LookDoc.from(it) },
                drop = (raw["drop"] as? JsonArray).orEmpty().mapNotNull { (it as? JsonPrimitive)?.takeIf { p -> p.isString }?.content },
            )
        }
    }
}
