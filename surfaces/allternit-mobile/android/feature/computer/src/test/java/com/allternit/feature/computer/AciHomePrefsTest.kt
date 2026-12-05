package com.allternit.feature.computer

import org.junit.Assert.assertEquals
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
}
