package com.allternit.feature.shell.look

import com.allternit.core.design.LookLogoStyle
import com.allternit.core.design.LookPart
import com.allternit.core.design.LookScreen
import com.allternit.core.design.LookSurface
import java.io.File
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The Look document against the fixture every surface shares (cmd/allternit-cloud-api/contracts/look.example.json). */
class LookModelTest {
    private val path = "cmd/allternit-cloud-api/contracts/look.example.json"
    private val fixture: JsonObject = Json.parseToJsonElement(
        generateSequence(File("").absoluteFile) { it.parentFile }.map { File(it, path) }.first { it.isFile }.readText(),
    ).jsonObject
    private val doc = LookDoc.from(fixture)
    private val none = emptyMap<String, Any>()

    private fun json(text: String): JsonElement = Json.parseToJsonElement(text)
    private fun screen(scope: String, surface: LookSurface) = LookScreen(surface, scope)

    @Test
    fun decodesTheFixtureAndWritesItBackUnchanged() {
        assertEquals(7L, doc.rev)
        val all = doc.allLook
        assertTrue(all.on)
        assertTrue(all.wallpaper.photo)
        assertEquals(LookTune(8, 12, 60), all.tune)
        assertEquals(1.2, all.art.density, 0.0)
        assertFalse(all.surfaces.getValue(LookSurface.Code))
        assertEquals(LookLogoChoice(LookLogoStyle.Golden, "#e8b84a", 90), all.logo)
        assertEquals("Good to see you", all.greeting)
        assertEquals(GlassPreset.Balanced, GlassPreset.of(all.glass))
        assertEquals("tetons.jpg", doc.photoList.single().name)
        assertEquals(1798070400000L, doc.photoList.single().addedAt)
        assertTrue(same(fixture, doc.toJson()))
    }

    @Test
    fun resolvesEachScreenOfTheFixture() {
        val bot = resolveLook(doc, screen("bot:bot_123", LookSurface.Bot), none)
        assertEquals(20, bot.look.glass[LookPart.Main])
        assertEquals(45, bot.look.glass[LookPart.Rail])
        assertEquals(LookText.Light, bot.look.text)
        assertEquals("tetons.jpg", bot.photo?.name)
        assertFalse(resolveLook(doc, screen("code:default", LookSurface.Code), none).show)
        // "Show on" is off for Code, and this workspace has no look of its own.
        assertFalse(resolveLook(doc, screen("code:other", LookSurface.Code), none).show)
        val project = resolveLook(doc, screen("project:chat:prj_789", LookSurface.Project), none)
        assertEquals("paper", project.look.wallpaper.variant)
        assertEquals("#0f766e", project.look.wallpaper.baseColor)
        assertNull(project.photo)
    }

    @Test
    fun keepsWhatItDoesNotKnow() {
        val newer = json(
            """{"v":1,"rev":2,"season":{"now":"winter"},"photos":[],
               "all":{"on":true,"wallpaper":{"kind":"look","photoId":null,"variant":"ascii-from-2028","baseColor":null},"sound":{}},
               "screens":{"bot:a":{"wallpaper":{}},"watch:face":{"on":false},"view:home":{"glass":{"main":10,"clock":5}}}}""",
        )
        val read = LookDoc.from(newer)
        // An unknown look cannot be drawn, so the default is, but the id stays in the document.
        assertEquals("aurora", read.allLook.wallpaper.variant)
        val changed = mergeLookDocs(read, read.copy(all = mergePatch(read.all, lookPatch { dim(40) })), read)
        for (saved in listOf(read.toJson(), changed.toJson(), lookToSend(changed, read).toJson())) {
            assertTrue(same(json("""{"now":"winter"}"""), saved["season"]))
            assertTrue(same((newer as JsonObject)["screens"], saved["screens"]))
            assertTrue(same(json("""{"kind":"look","photoId":null,"variant":"ascii-from-2028","baseColor":null}"""), (saved["all"] as JsonObject)["wallpaper"]))
            assertTrue(same(json("{}"), (saved["all"] as JsonObject)["sound"]))
        }
        assertEquals(40, changed.allLook.tune.dim)
    }

    @Test
    fun oldSettingsCountUntilTheScreenIsReset() {
        val old = mapOf(
            "appearance.stageBackground" to "dusk", "appearance.background.density" to 1.2f, "appearance.background.on.bot" to false,
            "appearance.stageBackground.for.bot:a" to "night",
            "appearance.stageBackground.for.project:project:chat:p" to "rain",
        )
        val start = LegacyLook.doc(old)
        assertFalse(start.allLook.on)
        assertEquals("dusk", start.allLook.wallpaper.variant)
        assertEquals(1.2, start.allLook.art.density, 0.0)
        assertFalse(start.allLook.surfaces.getValue(LookSurface.Bot))
        assertTrue(start.allLook.surfaces.getValue(LookSurface.Code))
        assertEquals("night", resolveLook(start, screen("bot:a", LookSurface.Bot), old).look.wallpaper.variant)
        assertEquals("rain", resolveLook(start, screen("project:chat:p", LookSurface.Project), old).look.wallpaper.variant)
        val reset = start.copy(all = mergePatch(start.all, lookPatch { on(true) }), screens = mapOf("bot:a" to FOLLOW_ALL_SCREENS))
        val bot = resolveLook(reset, screen("bot:a", LookSurface.Bot), old)
        assertEquals("dusk", bot.look.wallpaper.variant)
        // Reset is not a look of its own, and "Show on" is off for bots.
        assertFalse(bot.show)
    }

    @Test
    fun aColourFromBeforeLookIsNotCoveredByAPhotoOnAllScreens() {
        val old = mapOf("appearance.stageColor.for.bot:a" to "#112233")
        val bot = resolveLook(doc, screen("bot:a", LookSurface.Bot), old)
        assertFalse(bot.look.wallpaper.photo)
        assertEquals("#112233", bot.look.wallpaper.baseColor)
    }

    @Test
    fun aScreensOnWinsAndSurvivesDecodeMergeAndSend() {
        val base = LookDoc.from(json("""{"v":1,"rev":1,"all":{"on":false},"screens":{},"photos":[]}"""))
        val mine = base.copy(screens = mapOf("code:default" to lookPatch { on(true) }))
        val merged = mergeLookDocs(base, mine, base)
        for (read in listOf(LookDoc.from(merged.toJson()), lookToSend(merged, base))) {
            assertTrue(resolveLook(read, screen("code:default", LookSurface.Code), none).show)
            assertFalse(resolveLook(read, screen("view:home", LookSurface.Home), none).show)
        }
    }

    @Test
    fun mutedTextStaysReadableOnEveryPreset() {
        val tones = listOf(
            doc.photoList.single().tone,
            LookTone(0.9, Rgb(10, 10, 10), Rgb.White),
            LookTone(0.05, Rgb.Black, Rgb(250, 250, 250)),
        )
        for (tone in tones) for (dark in listOf(true, false)) for (preset in GlassPreset.entries) {
            val look = doc.allLook.copy(glass = preset.glass)
            val frost = frost(look, tone, dark)
            assertTrue(mutedContrast(tone, look.tune.dim, dark, frost.alpha.getValue(LookPart.Main).toDouble()) >= MIN_TEXT_CONTRAST - 0.01)
        }
    }

    @Test
    fun aPhotoOnThisPhoneOnlyIsNeverSent() {
        val local = doc.copy(all = mergePatch(doc.all, lookPatch { photo("local-1") }), photos = doc.photos + JsonObject(doc.photos[0] + ("id" to JsonPrimitive("local-1"))))
        val sent = lookToSend(local, doc)
        assertTrue(sent.sameAs(doc))
        assertFalse(sent.toJson().toString().contains("local-1"))
    }
}
