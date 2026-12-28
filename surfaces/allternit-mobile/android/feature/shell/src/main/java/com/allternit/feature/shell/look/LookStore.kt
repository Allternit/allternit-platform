package com.allternit.feature.shell.look

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.allternit.core.design.LookScreen
import com.allternit.core.design.LookSurface
import java.util.UUID
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

/** Where the stored look's text lives. */
internal interface LookDisk {
    fun read(): String?
    /** null removes it. */
    fun write(text: String?)
}

/**
 * The Look on this phone: `{ owner, doc }`, live in every screen. LookSync copies it to the account.
 * Main thread only.
 *
 * Who a look belongs to:
 * - Until the signed-in person is known ([setUser]) no stored look is shown; screens look as before.
 * - A look that belongs to someone else is wiped, photos included, before anything reads it.
 *   Signing out does the same.
 * - A look made while signed out passes to the next person who signs in on this phone. It can never
 *   hold an account's photo, because signing out wipes. If their account already has a look, the
 *   account's wins.
 *
 * The old settings are read, never written or deleted here.
 */
internal class LookStore(
    private val disk: LookDisk,
    val photos: LookPhotoFiles,
    /** The old settings, as SharedPreferences holds them. */
    private val legacy: () -> Map<String, *>,
) {
    /** Who the look is for. [Unknown] until sign-in state is known. */
    sealed interface User {
        data object Unknown : User
        data class Known(val id: String?) : User
    }

    var user: User by mutableStateOf(User.Unknown)
        private set
    private var current: StoredLook? by mutableStateOf(readDisk())
    /** Runs after a change made here, not for one from the account. */
    var onEdit: () -> Unit = {}

    private fun readDisk(): StoredLook? =
        disk.read()?.let { raw -> StoredLook.from(runCatching { Json.parseToJsonElement(raw) }.getOrNull()) }

    /** This person's stored look, or null while they have none or are not known yet. */
    val stored: StoredLook?
        get() = (user as? User.Known)?.let { known -> current?.takeIf { it.owner == known.id } }

    /** The document to show: the stored one, or the old settings read as one. */
    val doc: LookDoc get() = stored?.doc ?: LegacyLook.doc(legacy())

    fun resolve(screen: LookScreen): ResolvedLook = resolveLook(doc, screen, legacy())

    /** Whether the wallpaper [resolve] gives this screen is its own, in the same order: its entry, the bot's, the old device key. */
    fun hasOwnWallpaper(scope: String, botVariant: String?): Boolean {
        val saved = doc.screens[scope]?.get("wallpaper") as? JsonObject
        if (!saved.isNullOrEmpty() || botVariant != null) return true
        if (saved != null) return false
        val old = legacy()
        return LegacyLook.variant(old, scope) != null || LegacyLook.color(old, scope) != null
    }

    /** Say who is signed in (null: nobody). Runs the owner check before any reader sees the look. */
    fun setUser(id: String?) {
        val next = User.Known(id)
        if (next == user) return
        user = next
        val look = current
        val adopt = look != null && look.owner == null && id != null
        val foreign = if (look != null) look.owner != id else disk.read() != null
        if (look != null && adopt) {
            // The look as it is now is the starting point, so signing in uploads nothing.
            val start = look.doc.copy(rev = 0)
            commit(StoredLook(id, start, base = start))
        } else if (foreign) {
            current = null
            disk.write(null)
            photos.clear()
        }
        photos.keepOnly(id, adopt)
    }

    /** Save, and drop the files of photos that left the list. */
    private fun commit(next: StoredLook) {
        fun ids(look: StoredLook?) = look?.doc?.photos.orEmpty().mapNotNull { it.photoId }
        val kept = ids(next).toSet()
        val gone = ids(current).filter { it !in kept }
        val drop = (next.drop + gone.filter { !isDevicePhoto(it) }).distinct().filter { it !in kept }
        val saved = next.copy(drop = drop)
        current = saved
        disk.write(saved.toJson().toString())
        photos.delete(saved.owner, gone)
    }

    // MARK: From the account

    /** Take the account's document. [against] is what this phone last sent or saw. */
    fun applyAccount(remote: LookDoc?, against: LookDoc? = null) {
        val mine = stored
        if (remote == null) {
            // The account has no look. Keep this one, ready to be its first.
            if (mine != null) commit(mine.copy(doc = mine.doc.copy(rev = 0), base = mine.before.copy(rev = 0)))
            return
        }
        val owner = (user as? User.Known)?.id ?: return
        val merged = if (mine != null) mergeLookDocs(against ?: mine.before, mine.doc, remote) else remote
        val known = mine?.base
        if (mine != null && known != null && merged.rev == mine.doc.rev && merged.sameAs(mine.doc) && remote.rev == known.rev && remote.sameAs(known)) return
        commit(StoredLook(owner, merged, base = remote, drop = mine?.drop.orEmpty()))
    }

    /** A stored photo was deleted from the account. */
    fun forgetDropped(id: String) { stored?.let { commit(it.copy(drop = it.drop - id)) } }

    /** An uploaded photo gets the account's id. False when it was removed meanwhile. */
    fun photoUploaded(from: String, to: String): Boolean {
        val mine = stored?.takeIf { look -> look.doc.photos.any { it.photoId == from } } ?: return false
        // The file moves first: commit deletes whatever is left under the old id.
        photos.rename(mine.owner, from, to)
        commit(mine.copy(doc = mine.doc.withPhotoId(from, to)))
        return true
    }

    // MARK: Changes

    /** Does nothing until [setUser] has run. The first change starts from the old settings. */
    private fun edit(change: (LookDoc) -> LookDoc) {
        val known = user as? User.Known ?: return
        val before = stored ?: StoredLook(known.id, LegacyLook.doc(legacy()))
        val doc = change(before.doc).capped()
        if (doc.sameAs(before.doc)) return
        commit(before.copy(doc = doc, base = before.base ?: before.doc))
        onEdit()
    }

    /** Change All screens. Only the given settings change. Off also takes off every screen that was turned on by itself. */
    fun setAll(patch: JsonObject) = edit { doc ->
        val screens = if (patch["on"] != JsonPrimitive(false)) doc.screens else doc.screens.entries.mapNotNull { (scope, had) ->
            val next = if (had["on"] == JsonPrimitive(true)) JsonObject(had - "on") else had
            if (next === had || next.isNotEmpty()) scope to next else null
        }.toMap()
        doc.copy(all = mergePatch(doc.all, patch), screens = screens)
    }

    /** The on/off switch for one screen. Its other choices are kept. */
    fun setScreenOn(scope: String, on: Boolean) = edit { doc ->
        val rest = doc.screens[scope].orEmpty() - "on"
        // Off needs saying only while All screens is on.
        val next = JsonObject(if (on || doc.allLook.on) rest + ("on" to JsonPrimitive(on)) else rest)
        if (next.isEmpty()) doc.copy(screens = doc.screens - scope) else doc.withScreen(scope, next)
    }

    /**
     * Remember the look as it is now. The result puts it back: one screen's patch, or with null
     * All screens and every screen's patch. Photos stay in the list.
     */
    fun snapshot(scope: String?): () -> Unit {
        val before = doc
        return {
            edit { now ->
                if (scope == null) return@edit now.copy(all = before.all, screens = before.screens)
                val patch = before.screens[scope]
                if (patch != null) now.withScreen(scope, patch) else now.copy(screens = now.screens - scope)
            }
        }
    }

    /** Back to the defaults (Look off) for All screens. Photos and screens with their own look stay. */
    fun resetAll() = edit { doc -> doc.copy(all = JsonObject(doc.all + DEFAULT_ALL)) }

    private fun LookDoc.withScreen(scope: String, patch: JsonObject) = copy(screens = screens - scope + (scope to patch))

    /**
     * Change one screen. For a bot, a drawn look and its colour live only in `botProfile.stage`
     * (BotLookStore.saveStage): choosing a drawn look here just takes the bot's own photo off.
     */
    fun setScreen(scope: String, patch: JsonObject) = edit { doc ->
        val had = doc.screens[scope] ?: EMPTY
        var next = mergePatch(had, patch)
        val asked = patch["wallpaper"] as? JsonObject
        if (asked != null) {
            val whole = if (asked.isEmpty()) EMPTY else {
                // Saved whole, so a later change to All screens cannot alter half of it.
                val shown = resolveLook(doc, LookScreen(LookSurface.Other, scope), legacy()).look.wallpaper
                val w = JsonObject(
                    (had["wallpaper"] as? JsonObject).orEmpty() + mapOf<String, JsonElement>(
                        "kind" to JsonPrimitive(if (shown.photo) "photo" else "look"), "photoId" to orNull(shown.photoId),
                        "variant" to JsonPrimitive(shown.variant), "baseColor" to orNull(shown.baseColor),
                    ) + asked,
                )
                when {
                    !scope.startsWith("bot:") -> w
                    w["kind"] == JsonPrimitive("photo") -> JsonObject(w.filterKeys { it == "kind" || it == "photoId" })
                    else -> EMPTY
                }
            }
            next = JsonObject(next + ("wallpaper" to whole))
        }
        doc.withScreen(scope, next)
    }

    /** This screen follows All screens again, even over an old device key. For a bot, also save a null stage. */
    fun resetScreen(scope: String) = edit { it.withScreen(scope, FOLLOW_ALL_SCREENS) }

    /**
     * Add a prepared photo to the list; it is not selected. [owner] is who it was picked for. Over
     * the limit, the oldest photo no screen shows leaves the list. Throws with words for the person.
     */
    fun addPhoto(owner: User, name: String, photo: PreparedPhoto): LookPhoto {
        if (user != owner || owner !is User.Known) error("The account changed. Add the photo again.")
        val entry = LookPhoto(DEVICE_PHOTO_PREFIX + UUID.randomUUID(), name.take(200), photo.w, photo.h, photo.tone, System.currentTimeMillis())
        if (!photos.put(owner.id, entry.id, photo.jpeg)) error("There is no room on this phone for the photo.")
        edit { it.copy(photos = it.photos + entry.toJson()) }
        if (stored?.doc?.photos.orEmpty().none { it.photoId == entry.id }) {
            photos.delete(owner.id, listOf(entry.id))
            error("Your screens use all ${LookLimits.PHOTOS} photos. Remove one first.")
        }
        return entry
    }

    /** Remove a photo everywhere. Screens that showed it go back to a drawn look. */
    fun removePhoto(id: String) = edit { it.withoutPhoto(id) }

    private fun orNull(value: String?): JsonElement = value?.let { JsonPrimitive(it) } ?: JsonNull
}
