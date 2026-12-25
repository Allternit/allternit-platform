package com.allternit.feature.computer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The `allternit:aci:*` values are shared with web (rail-model.ts): the same JSON must read the same on both. */
class AciHomePrefsTest {
    @Test fun missingOrBrokenValuesFallBackToO5() {
        val s = AciHomePrefs.parse(null, null, null)
        assertEquals(AciViews.ids, s.order)
        assertEquals(listOf("browser", "computers"), s.big)
        assertEquals(AciHomeLayout.Grid, s.layout)
        assertEquals(AciViews.defaultWidgets, s.widgets)
        assertEquals(AciViewsState(), AciHomePrefs.parse("{not json", "tiles", "[1,2"))
    }

    @Test fun savedOrderComesFirstAndNewViewsKeepTheirO5Place() {
        val s = AciHomePrefs.parse("""{"order":["phones","browser","nope","phones"],"hidden":["teach","x"],"big":[]}""", "deck", """["next-task","bogus"]""")
        assertEquals(listOf("phones", "browser") + AciViews.ids.filter { it != "phones" && it != "browser" }, s.order)
        assertEquals(listOf("teach"), s.hidden)
        assertEquals(emptyList<String>(), s.big)
        assertEquals(AciHomeLayout.Deck, s.layout)
        assertEquals(listOf("next-task"), s.widgets)
        assertEquals(s.order.filter { it != "teach" }, s.visible)
    }

    @Test fun encodeReadsBackTheSameState() {
        val s = AciViewsState().move(0, 3).toggleHidden("files").toggleBig("projects").withLayout(AciHomeLayout.List).toggleWidget("needs-you")
        assertEquals(s, AciHomePrefs.parse(AciHomePrefs.encodeViews(s), s.layout.raw, AciHomePrefs.encodeWidgets(s)))
    }

    /** D2-10a: the dock key and the four widget ids are the shared contract (web #1683, iOS #3774). */
    @Test fun dockAndWidgetIdsMatchTheSharedContract() {
        assertEquals("allternit:aci:dock", AciHomePrefs.KEY_DOCK)
        assertEquals(listOf("browser", "computers", "projects", "automation", "artifacts", "files", "catalog"), AciViewsState().dock)
        val s = AciHomePrefs.parse(null, null, """["usage","next-task","bogus"]""", """["files","nope","files","browser"]""")
        assertEquals(listOf("usage", "next-task"), s.widgets)
        assertEquals(listOf("files", "browser"), s.dock)
        // The home shows every widget that is on, in console order.
        assertEquals(listOf("usage", "next-task"), s.homeWidgets)
        assertEquals(listOf("computers", "needs-you", "next-task"), AciViewsState().homeWidgets)
        assertEquals(listOf("browser"), s.copy(hidden = listOf("files")).dockPins)
    }

    /** Customize: `bottom` groups the tabs; a layout without it reads as before, and a save keeps what it does not know. */
    @Test fun bottomTabsGroupTheAciDrawerAndOldLayoutsStayAsTheyAre() {
        val old = """{"order":["files","browser"],"hidden":["teach"],"big":["files"],"later":{"a":1}}"""
        val s = AciHomePrefs.parse(old, null, null)
        assertEquals(emptyList<String>(), s.tabs.bottom)
        assertEquals("files", s.visible.first())

        val moved = s.withTabs(s.tabs.flipped("files"))
        assertEquals("files", moved.visible.last())
        assertEquals("files", moved.dockPins.last())
        val saved = AciHomePrefs.encodeViews(moved, old)
        assertTrue(saved.contains(""""later":{"a":1}"""))
        assertEquals(moved, AciHomePrefs.parse(saved, null, null))

        val removed = moved.withTabs(moved.tabs.without("files"))
        assertEquals(setOf("files", "teach"), removed.hidden.toSet())
        assertTrue(!AciHomePrefs.encodeViews(removed, saved).contains("bottom"))
    }

    /** `hidden` counts only once the hide control has written it, and one mode always stays. */
    @Test fun hiddenModesNeedHideSetAndOneModeStays() {
        assertEquals(emptyList<String>(), ModesPref.parse("""{"order":["code","chat"],"hidden":["code"]}""").hidden)
        assertEquals(listOf("code"), ModesPref.parse("""{"hidden":["code"],"hideSet":true}""").hidden)
        assertEquals(emptyList<String>(), ModesPref.parse("""{"hidden":["chat","code","bot","browser"],"hideSet":true}""").hidden)

        val one = listOf("chat", "code", "bot", "browser").fold(ModesPref()) { p, id -> p.toggleHidden(id) }
        assertEquals(listOf("browser"), one.shown)
        assertEquals(one, ModesPref.parse(one.encode("""{"later":1}""")))
        assertTrue(one.encode("""{"later":1}""").contains(""""later":1"""))
        assertTrue(!ModesPref().encode(null).contains("hideSet"))
    }

    /** A5 gap b: samples from several computers average per time bucket, oldest first; old and empty buckets drop out. */
    @Test fun cpuBucketsAverageAcrossComputersAndSkipEmptyBuckets() {
        val now = 86_400_000L * 10
        val hour = 3_600_000L
        val a = listOf((now - 23 * hour) to 10.0, (now - hour / 2) to 50.0, (now - 30 * hour) to 99.0)
        val b = listOf((now - hour / 4) to 70.0)
        assertEquals(listOf(10.0, 60.0), aciBucketCpu(listOf(a, b), now, columns = 24))
        assertEquals(emptyList<Double>(), aciBucketCpu(emptyList(), now))
    }
}
