package com.allternit.feature.shell.look

import com.allternit.core.design.LookLogoStyle
import com.allternit.core.design.LookPart
import com.allternit.core.design.LookScreen
import com.allternit.core.design.LookSurface
import com.allternit.feature.shell.backdrop.AsciiCharMode
import com.allternit.feature.shell.backdrop.AsciiCharSize
import com.allternit.feature.shell.backdrop.AsciiColourMode
import com.allternit.feature.shell.backdrop.BackdropMotion
import com.allternit.feature.shell.backdrop.StageBackdrops
import java.math.BigDecimal
import java.math.RoundingMode
import kotlin.math.roundToInt
import kotlin.math.roundToLong
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.jsonObject

/**
 * The Look document: one wallpaper, glass and logo choice for the whole app, with per-screen
 * patches. Shared with the web, iOS and cloud-api (contracts/look.example.json).
 *
 * The document stays JSON and is read through typed views. That is what keeps empty objects, and
 * look ids and fields a newer app wrote, when this one saves. No Android, storage or network here.
 */
internal object LookLimits {
    const val DOC_BYTES = 64 * 1024
    const val SCREENS = 128
    const val PHOTOS = 12
    const val PHOTO_BYTES = 2 * 1024 * 1024
    /** Long edge a photo is resized to before it is stored. */
    const val PHOTO_EDGE = 2560
    const val GREETING = 80
}

/** A photo id that starts with this exists on this phone only and is never part of a document that is sent. */
internal const val DEVICE_PHOTO_PREFIX = "local-"
internal fun isDevicePhoto(id: String?): Boolean = id != null && id.startsWith(DEVICE_PHOTO_PREFIX)

// MARK: - Typed views

/** Colour of the text: Auto follows the wallpaper. "light" text means the dark theme. */
internal enum class LookText(val raw: String) { Auto("auto"), Dark("dark"), Light("light") }

/** [photo]: a photo is chosen ([photoId]); otherwise the drawn look [variant] on [baseColor]. */
internal data class LookWallpaperChoice(val photo: Boolean, val photoId: String?, val variant: String, val baseColor: String?)
/** 0-100. [light] is the moving light on a photo, movement on a drawn look. */
internal data class LookTune(val blur: Int, val dim: Int, val light: Int)
internal data class LookArt(
    val motion: BackdropMotion, val colour: AsciiColourMode, val chars: AsciiCharMode,
    val charSize: AsciiCharSize, val density: Double, val veil: Int,
)
internal data class LookLogoChoice(val style: LookLogoStyle, val color: String?, val opacity: Int)

/** Every setting of one screen, or of All screens. [glass] is 0-100 see-through per part. */
internal data class Look(
    val on: Boolean,
    val wallpaper: LookWallpaperChoice,
    val tune: LookTune,
    val art: LookArt,
    val surfaces: Map<LookSurface, Boolean>,
    val glass: Map<LookPart, Int>,
    val text: LookText,
    val readable: Boolean,
    val logo: LookLogoChoice,
    val greeting: String,
)

internal data class LookPhoto(val id: String, val name: String, val w: Int, val h: Int, val tone: LookTone, val addedAt: Long)

/** The glass presets, by part in [LookPart] order. */
internal enum class GlassPreset(val label: String, private vararg val amounts: Int) {
    Subtle("Subtle", 18, 12, 22, 10, 14, 8),
    Balanced("Balanced", 45, 34, 45, 30, 40, 14),
    Glass("Glass", 78, 66, 70, 52, 62, 26),
    Solid("Solid", 0, 0, 0, 0, 0, 0);

    val glass: Map<LookPart, Int> get() = LookPart.entries.associateWith { amounts[it.ordinal] }

    companion object {
        /** The preset these values equal, or null once a slider has been moved. */
        fun of(glass: Map<LookPart, Int>): GlassPreset? = entries.firstOrNull { it.glass == glass }
    }
}

// MARK: - JSON helpers

internal val EMPTY = JsonObject(emptyMap())
/** Written into a wallpaper or logo to say "none"; different from leaving the key out. */
private fun textOrNull(value: String?): JsonElement = value?.let { JsonPrimitive(it) } ?: JsonNull

/** Deep equality. Key order and number spelling (1 or 1.0) do not count: the server keeps neither. */
internal fun same(a: JsonElement?, b: JsonElement?): Boolean = when {
    a === b -> true
    a is JsonObject && b is JsonObject -> a.size == b.size && a.all { (k, v) -> k in b && same(v, b[k]) }
    a is JsonArray && b is JsonArray -> a.size == b.size && a.indices.all { same(a[it], b[it]) }
    a is JsonPrimitive && b is JsonPrimitive ->
        a == b || (!a.isString && !b.isString && a.doubleOrNull != null && a.doubleOrNull == b.doubleOrNull)
    else -> false
}

/** [patch] over [base]: groups merge field by field, anything else is replaced. */
internal fun mergePatch(base: JsonObject, patch: JsonObject): JsonObject = JsonObject(
    base + patch.mapValues { (key, v) -> if (v is JsonObject) JsonObject((base[key] as? JsonObject).orEmpty() + v) else v },
)

private class Found<out T>(val value: T)
private typealias Rule<T> = (JsonElement) -> Found<T>?

private fun text(v: JsonElement): String? = (v as? JsonPrimitive)?.takeIf { it.isString }?.content
private fun number(v: JsonElement?): Double? = (v as? JsonPrimitive)?.takeIf { !it.isString }?.doubleOrNull?.takeIf { it.isFinite() }
private val HEX = Regex("^#[0-9a-fA-F]{6}$")

private val bool: Rule<Boolean> = { v -> (v as? JsonPrimitive)?.takeIf { !it.isString }?.booleanOrNull?.let { Found(it) } }
private fun whole(range: IntRange): Rule<Int> = { v -> number(v)?.let { Found(it.coerceIn(range.first.toDouble(), range.last.toDouble()).roundToInt()) } }
private val percent = whole(0..100)
private val density: Rule<Double> = { v -> number(v)?.let { Found(it.coerceIn(0.4, 1.6)) } }
private val variant: Rule<String> = { v -> text(v)?.takeIf { StageBackdrops.isVariant(it) }?.let { Found(it) } }
private val hex: Rule<String?> = { v -> if (v is JsonNull) Found(null) else text(v)?.takeIf { HEX.matches(it) }?.let { Found(it) } }
private val photoRef: Rule<String?> = { v -> if (v is JsonNull) Found(null) else text(v)?.takeIf { it.isNotEmpty() && it.length <= 128 }?.let { Found(it) } }
private fun <T> oneOf(find: (String) -> T?): Rule<T> = { v -> text(v)?.let(find)?.let { Found(it) } }

/** Reads a look out of layers, strongest first. A value this app cannot read is passed over, so the next layer counts. */
private class Layers(private val layers: List<JsonObject>) {
    fun <T> find(group: String?, key: String, rule: Rule<T>): Found<T>? {
        for (layer in layers) {
            val holder = if (group == null) layer else layer[group] as? JsonObject
            holder?.get(key)?.let(rule)?.let { return it }
        }
        return null
    }

    /** [DEFAULT_ALL] is always the last layer and holds every field. */
    fun <T> get(group: String?, key: String, rule: Rule<T>): T = checkNotNull(find(group, key, rule)) { "no default for $key" }.value
}

/** All screens as it starts: off, so nothing changes until the person turns it on. */
internal val DEFAULT_ALL: JsonObject = Json.parseToJsonElement(
    """
    {
      "on": false,
      "wallpaper": { "kind": "look", "photoId": null, "variant": "aurora", "baseColor": null },
      "tune": { "blur": 0, "dim": 12, "light": 60 },
      "art": { "motion": "normal", "colour": "scene", "chars": "design", "charSize": "medium", "density": 1, "veil": 35 },
      "surfaces": { "home": true, "bot": true, "group": true, "project": true, "code": true, "other": true },
      "glass": { "rail": 45, "main": 34, "side": 45, "composer": 30, "cards": 40, "menus": 14 },
      "text": "auto",
      "readable": true,
      "logo": { "style": "original", "color": null, "opacity": 100 },
      "greeting": ""
    }
    """,
).jsonObject

/** The look the layers add up to, strongest first. "Show on" and the greeting come from All screens only. */
private fun readLook(over: List<JsonObject>, all: JsonObject): Look {
    val own = Layers(over + all + DEFAULT_ALL)
    val shared = Layers(listOf(all, DEFAULT_ALL))
    return Look(
        on = own.get(null, "on", bool),
        wallpaper = LookWallpaperChoice(
            photo = own.get("wallpaper", "kind", oneOf { when (it) { "photo" -> true; "look" -> false; else -> null } }),
            photoId = own.get("wallpaper", "photoId", photoRef),
            variant = own.get("wallpaper", "variant", variant),
            baseColor = own.get("wallpaper", "baseColor", hex),
        ),
        tune = LookTune(own.get("tune", "blur", percent), own.get("tune", "dim", percent), own.get("tune", "light", percent)),
        art = LookArt(
            motion = own.get("art", "motion", oneOf { BackdropMotion.from(it) }),
            colour = own.get("art", "colour", oneOf { AsciiColourMode.from(it) }),
            chars = own.get("art", "chars", oneOf { AsciiCharMode.from(it) }),
            charSize = own.get("art", "charSize", oneOf { AsciiCharSize.from(it) }),
            density = own.get("art", "density", density),
            veil = own.get("art", "veil", whole(20..70)),
        ),
        surfaces = LookSurface.entries.associateWith { shared.get("surfaces", it.raw, bool) },
        glass = LookPart.entries.associateWith { own.get("glass", it.raw, percent) },
        text = own.get(null, "text", oneOf { raw -> LookText.entries.firstOrNull { it.raw == raw } }),
        readable = own.get(null, "readable", bool),
        logo = LookLogoChoice(
            style = own.get("logo", "style", oneOf { raw -> LookLogoStyle.entries.firstOrNull { it.raw == raw } }),
            color = own.get("logo", "color", hex),
            opacity = own.get("logo", "opacity", percent),
        ),
        greeting = shared.get(null, "greeting") { v -> text(v)?.let { Found(it.take(LookLimits.GREETING)) } },
    )
}

// MARK: - The document

internal val JsonObject.photoId: String? get() = get("id")?.let(::text)?.takeIf { it.isNotEmpty() }
internal val JsonObject.addedAt: Long get() = number(get("addedAt"))?.roundToLong() ?: 0

private fun readPhoto(json: JsonObject): LookPhoto? {
    val tone = json["tone"] as? JsonObject ?: return null
    fun rgb(key: String): Rgb? = (tone[key] as? JsonArray)?.takeIf { it.size == 3 }?.mapNotNull { number(it)?.coerceIn(0.0, 255.0) }
        ?.takeIf { it.size == 3 }?.let { Rgb(it[0], it[1], it[2]) }
    val w = number(json["w"])?.roundToInt() ?: 0
    val h = number(json["h"])?.roundToInt() ?: 0
    if (w <= 0 || h <= 0) return null
    return LookPhoto(
        id = json.photoId ?: return null,
        name = json["name"]?.let(::text).orEmpty().take(200),
        w = w, h = h,
        tone = LookTone(number(tone["avg"])?.coerceIn(0.0, 1.0) ?: return null, rgb("lo") ?: return null, rgb("hi") ?: return null),
        addedAt = json.addedAt,
    )
}

internal fun LookPhoto.toJson(): JsonObject {
    fun rgb(c: Rgb) = JsonArray(listOf(c.r, c.g, c.b).map { JsonPrimitive(it.roundToInt()) })
    return JsonObject(
        mapOf(
            "id" to JsonPrimitive(id), "name" to JsonPrimitive(name), "w" to JsonPrimitive(w), "h" to JsonPrimitive(h),
            "tone" to JsonObject(mapOf("avg" to JsonPrimitive(tone.avg), "lo" to rgb(tone.lo), "hi" to rgb(tone.hi))),
            "addedAt" to JsonPrimitive(addedAt),
        ),
    )
}

/**
 * One document. [all] always holds every setting; [screens] holds each screen's patch as saved;
 * [photos] is oldest first; [extra] is whatever else a newer app put at the top.
 */
internal class LookDoc(
    val rev: Long,
    val all: JsonObject,
    val screens: Map<String, JsonObject> = emptyMap(),
    val photos: List<JsonObject> = emptyList(),
    val extra: Map<String, JsonElement> = emptyMap(),
) {
    /** The photos this app can show. */
    val photoList: List<LookPhoto> by lazy { photos.mapNotNull(::readPhoto) }
    /** All screens, for the panel. */
    val allLook: Look by lazy { readLook(emptyList(), all) }

    fun copy(
        rev: Long = this.rev, all: JsonObject = this.all, screens: Map<String, JsonObject> = this.screens, photos: List<JsonObject> = this.photos,
    ) = LookDoc(rev, all, screens, photos, extra)

    fun toJson(): JsonObject = JsonObject(
        extra + mapOf(
            "v" to JsonPrimitive(1), "rev" to JsonPrimitive(rev), "all" to all,
            "screens" to JsonObject(screens), "photos" to JsonArray(photos),
        ),
    )

    /** The same settings; [rev] does not count. */
    fun sameAs(other: LookDoc): Boolean = same(copy(rev = 0).toJson(), other.copy(rev = 0).toJson())

    companion object {
        private val KNOWN = setOf("v", "rev", "all", "screens", "photos")
        val Default = LookDoc(0, DEFAULT_ALL)

        /** Any JSON becomes a usable document. Never throws. */
        fun from(input: JsonElement?): LookDoc {
            val raw = input as? JsonObject ?: return Default
            val screens = (raw["screens"] as? JsonObject).orEmpty().entries.mapNotNull { (scope, v) -> (v as? JsonObject)?.let { scope to it } }
            val photos = (raw["photos"] as? JsonArray).orEmpty().filterIsInstance<JsonObject>().filter { it.photoId != null }.associateBy { it.photoId }
            return LookDoc(
                rev = number(raw["rev"])?.takeIf { it >= 0 }?.toLong() ?: 0,
                all = mergePatch(DEFAULT_ALL, raw["all"] as? JsonObject ?: EMPTY),
                screens = screens.toMap(),
                photos = photos.values.toList(),
                extra = raw.filterKeys { it !in KNOWN },
            ).capped()
        }
    }
}

/** What Reset saves for one screen: nothing of its own, and its old device key no longer counts. */
internal val FOLLOW_ALL_SCREENS: JsonObject = JsonObject(mapOf("wallpaper" to EMPTY))

/** Whether the patch sets anything itself. */
internal fun hasOwnLook(patch: JsonObject?): Boolean = patch.orEmpty().values.any { it !is JsonObject || it.isNotEmpty() }

// MARK: - Old settings

/**
 * The backgrounds this phone kept before the Look, as SharedPreferences "allternit_shell" holds
 * them (StageBackdropStore, BotLookStore). Read only; never written or deleted from here.
 */
internal object LegacyLook {
    const val PREFIX = "appearance."
    private const val SCREEN_VARIANT = "appearance.stageBackground.for."
    private const val SCREEN_COLOR = "appearance.stageColor.for."
    private const val BACKGROUND = "appearance.background."

    /** The document to use while none is stored. Only an explicit old "off" is carried over. */
    fun doc(prefs: Map<String, *>): LookDoc {
        val art = buildMap<String, JsonElement> {
            for (key in listOf("motion", "colour", "chars", "charSize")) (prefs[BACKGROUND + key] as? String)?.let { put(key, JsonPrimitive(it)) }
            for (key in listOf("density", "veil")) (prefs[BACKGROUND + key] as? Float)?.takeIf { it.isFinite() }?.let {
                // A Float widened to Double reads 1.2 as 1.2000000476.
                put(key, JsonPrimitive(BigDecimal(it.toString()).setScale(2, RoundingMode.HALF_UP).toDouble()))
            }
        }
        val off = listOf("bot", "group", "project", "code").filter { prefs["${BACKGROUND}on.$it"] == false }
        val own = JsonObject(
            mapOf(
                "wallpaper" to JsonObject(listOfNotNull(knownVariant(prefs["appearance.stageBackground"])?.let { "variant" to JsonPrimitive(it) }).toMap()),
                "art" to JsonObject(art),
                "surfaces" to JsonObject(off.associateWith { JsonPrimitive(false) }),
            ),
        )
        // Read once through the rules, so an old value out of range is not carried into the document.
        return LookDoc(0, mergePatch(DEFAULT_ALL, writeLook(readLook(emptyList(), own))))
    }

    /** One screen's old background, or null. */
    fun variant(prefs: Map<String, *>, scope: String): String? =
        knownVariant(prefs[SCREEN_VARIANT + scope])
            // Android project homes saved theirs under "project:" + a scope that already starts with it.
            ?: if (scope.startsWith("project:")) knownVariant(prefs[SCREEN_VARIANT + "project:" + scope]) else null

    /** Only bots ever had a colour. */
    fun color(prefs: Map<String, *>, scope: String): String? =
        if (scope.startsWith("bot:")) (prefs[SCREEN_COLOR + scope] as? String)?.takeIf { HEX.matches(it) } else null

    private fun knownVariant(v: Any?): String? = (v as? String)?.takeIf { StageBackdrops.isVariant(it) }

    private fun writeLook(look: Look): JsonObject = lookPatch {
        drawnLook(look.wallpaper.variant, look.wallpaper.baseColor)
        motion(look.art.motion); colour(look.art.colour); chars(look.art.chars); charSize(look.art.charSize)
        density(look.art.density); veil(look.art.veil)
        look.surfaces.forEach { (surface, on) -> showOn(surface, on) }
    }
}

// MARK: - Resolve

/** [show]: draw the Look wallpaper here. [photo] is set when the wallpaper is a photo in the list. */
internal data class ResolvedLook(val look: Look, val show: Boolean, val photo: LookPhoto?)

/**
 * The look of one screen, field by field, first match wins: the screen's patch, a bot's synced
 * `botProfile.stage`, the screen's old device key, then All screens. A patch with a `wallpaper`
 * object, even an empty one, switches the old device key off for good.
 */
internal fun resolveLook(doc: LookDoc, screen: LookScreen, legacy: Map<String, *>): ResolvedLook {
    val scope = screen.scope
    val patch = scope?.let { doc.screens[it] }
    val isBot = scope?.startsWith("bot:") == true

    val useOld = scope != null && patch?.get("wallpaper") !is JsonObject
    val oldVariant = if (useOld) LegacyLook.variant(legacy, scope!!) else null
    val oldColor = if (useOld) LegacyLook.color(legacy, scope!!) else null
    val old = JsonObject(
        mapOf(
            "wallpaper" to JsonObject(
                buildMap {
                    if (oldVariant != null) { put("kind", JsonPrimitive("look")); put("variant", JsonPrimitive(oldVariant)) }
                    // A colour chosen before Look is a drawn look too, so All screens' photo does not cover it.
                    if (oldColor != null) { put("kind", JsonPrimitive("look")); put("baseColor", JsonPrimitive(oldColor)) }
                },
            ),
        ),
    )
    val stage = screen.botVariant?.takeIf { isBot && StageBackdrops.isVariant(it) }?.let {
        lookPatch { drawnLook(it, screen.botColor?.takeIf(HEX::matches)) }
    }

    var look = readLook(listOfNotNull(patch, stage, old), doc.all)
    val photo = if (look.wallpaper.photo) doc.photoList.firstOrNull { it.id == look.wallpaper.photoId } else null
    // A photo that was deleted or has not synced yet falls back to the drawn look.
    if (look.wallpaper.photo && photo == null) look = look.copy(wallpaper = look.wallpaper.copy(photo = false))

    // A screen with a look of its own keeps it when its surface is switched off.
    val own = hasOwnLook(patch) || stage != null || oldVariant != null
    val show = look.on && !screen.opaque && (own || look.surfaces[screen.surface] == true)
    return ResolvedLook(look, show, photo)
}

// MARK: - Contrast floor

/** [alpha]: opacity 0-1 of each part's veil. [held]: parts shown more solid than their slider asks. */
internal data class Frost(val alpha: Map<LookPart, Float>, val floor: Double, val held: List<LookPart>) {
    companion object {
        val Solid = Frost(LookPart.entries.associateWith { 1f }, 1.0, emptyList())
    }
}

/** Muted text is this share of the text colour over its backing. */
internal const val MUTED_TEXT = 0.76
internal const val MIN_TEXT_CONTRAST = 4.5

/** Contrast of muted text over the wallpaper's worst area under a veil of this opacity. */
internal fun mutedContrast(tone: LookTone, dim: Int, dark: Boolean, alpha: Double): Double {
    // Light text fails over the brightest area, dark text over the darkest.
    val wall = (if (dark) tone.hi else tone.lo).dimmed(dim / 100.0)
    val behind = wall.mix(LookTheme.base(dark), alpha)
    val a = behind.luminance
    val b = behind.mix(LookTheme.text(dark), MUTED_TEXT).luminance
    return (maxOf(a, b) + 0.05) / (minOf(a, b) + 0.05)
}

/**
 * Veil opacities from the glass sliders, raised until muted text reaches 4.5:1. The composer and
 * cards sit on the main veil, so they need only 60% of the floor. Menus are never raised.
 */
internal fun frost(look: Look, tone: LookTone, dark: Boolean): Frost {
    var step = 0
    while (step < 50 && mutedContrast(tone, look.tune.dim, dark, step / 50.0) < MIN_TEXT_CONTRAST) step++
    val floor = step / 50.0
    val held = mutableListOf<LookPart>()
    val alpha = LookPart.entries.associateWith { part ->
        val asked = 1 - (look.glass[part] ?: 0) / 100.0
        val min = when {
            !look.readable || part == LookPart.Menus -> 0.0
            part == LookPart.Composer || part == LookPart.Cards -> floor * 0.6
            else -> floor
        }
        if (min > asked + 0.005) held += part
        maxOf(asked, min).toFloat()
    }
    return Frost(alpha, floor, held)
}

// MARK: - Changes

/** Builds a patch with only the settings that are named: `lookPatch { on(true); glass(GlassPreset.Subtle) }`. */
internal fun lookPatch(build: LookPatch.() -> Unit): JsonObject = LookPatch().apply(build).toJson()

internal class LookPatch {
    private val top = linkedMapOf<String, JsonElement>()
    private val groups = linkedMapOf<String, LinkedHashMap<String, JsonElement>>()
    private fun put(group: String, key: String, value: JsonElement) { groups.getOrPut(group) { linkedMapOf() }[key] = value }
    private fun put(group: String, key: String, value: Int) = put(group, key, JsonPrimitive(value.coerceIn(0, 100)))

    fun on(value: Boolean) { top["on"] = JsonPrimitive(value) }
    fun text(value: LookText) { top["text"] = JsonPrimitive(value.raw) }
    fun readable(value: Boolean) { top["readable"] = JsonPrimitive(value) }
    /** All screens only. */
    fun greeting(value: String) { top["greeting"] = JsonPrimitive(value.take(LookLimits.GREETING)) }

    fun photo(id: String) { put("wallpaper", "kind", JsonPrimitive("photo")); put("wallpaper", "photoId", JsonPrimitive(id)) }
    fun drawnLook(variant: String, baseColor: String?) {
        put("wallpaper", "kind", JsonPrimitive("look")); put("wallpaper", "variant", JsonPrimitive(variant)); put("wallpaper", "baseColor", textOrNull(baseColor))
    }
    /** Only the drawn look's own colour (null: the theme). */
    fun baseColor(value: String?) = put("wallpaper", "baseColor", textOrNull(value))
    /** The wallpaper follows All screens again; the rest of the screen's look stays. */
    fun followWallpaper() { groups["wallpaper"] = linkedMapOf() }

    fun blur(value: Int) = put("tune", "blur", value)
    fun dim(value: Int) = put("tune", "dim", value)
    fun light(value: Int) = put("tune", "light", value)

    fun motion(value: BackdropMotion) = put("art", "motion", JsonPrimitive(value.raw))
    fun colour(value: AsciiColourMode) = put("art", "colour", JsonPrimitive(value.raw))
    fun chars(value: AsciiCharMode) = put("art", "chars", JsonPrimitive(value.raw))
    fun charSize(value: AsciiCharSize) = put("art", "charSize", JsonPrimitive(value.raw))
    fun density(value: Double) = put("art", "density", JsonPrimitive(value.coerceIn(0.4, 1.6)))
    fun veil(value: Int) = put("art", "veil", value.coerceIn(20, 70))

    fun glass(part: LookPart, value: Int) = put("glass", part.raw, value)
    fun glass(preset: GlassPreset) = preset.glass.forEach { (part, value) -> glass(part, value) }

    /** All screens only. */
    fun showOn(surface: LookSurface, value: Boolean) = put("surfaces", surface.raw, JsonPrimitive(value))

    fun logoStyle(value: LookLogoStyle) = put("logo", "style", JsonPrimitive(value.raw))
    /** null: the style's own colour. */
    fun logoColor(value: String?) = put("logo", "color", textOrNull(value))
    fun logoOpacity(value: Int) = put("logo", "opacity", value)

    fun toJson(): JsonObject = JsonObject(top + groups.mapValues { JsonObject(it.value) })
}
