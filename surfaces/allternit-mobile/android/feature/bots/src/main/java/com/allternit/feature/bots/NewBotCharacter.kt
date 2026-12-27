package com.allternit.feature.bots

import com.allternit.core.api.ApiJson
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

/**
 * The character a new bot gets when nobody picked one (iOS NewBotCharacter). The pool and the rule are
 * `contracts/new-bot-character.json` (NewBotCharacterTest compares them).
 */
object NewBotCharacter {
    /** "<pack>/<sprite>" in contract order. */
    val pool: List<String> = listOf(
        "gizzi-youtube/goldie", "gizzi-youtube/rimraf", "gizzi-youtube/yessir", "gizzi-youtube/modem",
        "gizzi-youtube/spicy", "gizzi-youtube/gem", "gizzi-youtube/host", "gizzi-youtube/moon",
        "gizzi-youtube/drop", "gizzi-youtube/acolyte", "gizzi-youtube/ini",
        "originals/cubo", "originals/drip", "originals/lozen", "originals/ova",
        "originals/pip", "originals/hex", "originals/nimbo", "originals/tri",
        "creatures/fern", "creatures/axi", "creatures/otis", "creatures/milo",
        "alloy-classic/bolt", "alloy-classic/dial", "alloy-classic/clank", "alloy-classic/fable",
        "alloy-classic/hertz", "alloy-classic/gasket", "alloy-classic/echo-unit", "alloy-classic/atlas",
        "magic/emberwhelp", "magic/moss-golem", "magic/wisp-lantern", "magic/runefox",
        "soft-vinyl/jun", "soft-vinyl/ama", "soft-vinyl/nova", "soft-vinyl/theo",
    )

    fun sheet(id: String) = "/avatar-packs/$id-sheet.webp"

    /**
     * The sheet worn by the fewest bots; ties go to the earliest in pool order. [preferred] (a template's own look)
     * wins when it is among the least worn. Worn sheets compare by path ending, so absolute URLs count.
     */
    fun pick(worn: List<String>, preferred: String? = null): String {
        fun count(sheet: String) = worn.count { it.endsWith(sheet) }
        val sheets = pool.map(::sheet)
        val least = sheets.minOf(::count)
        if (preferred != null && count(preferred) <= least) return preferred
        return sheets.first { count(it) == least }
    }

    /** The pick when the sheets come from a roster read: null means it couldn't be read, so any pool character. */
    fun pickForRoster(worn: List<String>?, preferred: String): String =
        if (worn == null) sheet(pool.random()) else pick(worn, preferred)

    /** A template's create body wearing [sheet]; unchanged when that is its own look or it has no sprite sheet (A://). */
    fun wearing(body: JsonObject, sheet: String): JsonObject {
        val config = body["config"] as? JsonObject ?: return body
        val baked = config["avatar"] as? JsonObject ?: return body
        val own = wornSheet(config) ?: return body
        if (own == sheet) return body
        val avatar = assigned(baked, sheet)
        return JsonObject(body + mapOf("config" to JsonObject(config + ("avatar" to avatar)), "avatar" to JsonPrimitive(avatar.toString())))
    }

    /** `pet.spriteUrl` of a bot's `config.avatar` (an object or a JSON string of one). */
    fun wornSheet(config: JsonObject?): String? {
        val pet = obj(config?.get("avatar"))?.get("pet") as? JsonObject
        return (pet?.get("spriteUrl") as? JsonPrimitive)?.takeIf { it.isString }?.content
    }

    /** A template's baked avatar, wearing [sheet] instead of its own look. */
    private fun assigned(baked: JsonObject, sheet: String): JsonObject {
        val pet = JsonObject((baked["pet"] as? JsonObject).orEmpty() + ("spriteUrl" to JsonPrimitive(sheet)))
        return JsonObject(baked - "look" + mapOf("pet" to pet, "assigned" to JsonPrimitive(true)))
    }

    private fun obj(v: Any?): JsonObject? = when (v) {
        is JsonObject -> v
        is JsonPrimitive -> runCatching { ApiJson.default.parseToJsonElement(v.content) as? JsonObject }.getOrNull()
        else -> null
    }
}
