package com.allternit.feature.shell

import android.content.SharedPreferences
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** Shell IA 12-04 step A3: the rail sections store (SharedPreferences, device-local) and its pure operations. */
class RailSectionsPrefsTest {
    private val view = RailSectionItem(RailSectionItem.KIND_VIEW, "projects")
    private val chat = RailSectionItem(RailSectionItem.KIND_SESSION, "s1")

    @Test
    fun shipsWithNoSectionsAndRecentsTen() {
        val prefs = FakePrefs()
        assertTrue(RailSectionsPrefs.load(prefs).isEmpty())
        assertEquals(10, RailSectionsPrefs.recentsCount(prefs))
    }

    @Test
    fun writeThenReadRoundTrips() {
        val prefs = FakePrefs()
        var s = RailSectionsPrefs.add(emptyList(), "  Work \"A\"  ", "a")
        s = RailSectionsPrefs.addItem(s, "a", view)
        s = RailSectionsPrefs.addItem(s, "a", chat)
        s = RailSectionsPrefs.toggle(s, "a")
        RailSectionsPrefs.save(prefs, s)
        assertTrue(prefs.values.containsKey("allternit:rail:sections"))
        val back = RailSectionsPrefs.load(prefs)
        assertEquals(listOf(RailSection("a", "Work \"A\"", listOf(view, chat), open = false)), back)
    }

    @Test
    fun readsTheWebShape() {
        val raw = """[{"id":"x","name":"Team","items":[{"kind":"view","id":"files"},{"kind":"session","id":"s9"}],"open":true}]"""
        assertEquals(listOf(RailSection("x", "Team", listOf(RailSectionItem("view", "files"), RailSectionItem("session", "s9")))), RailSectionsPrefs.parse(raw))
    }

    @Test
    fun badDataParsesSafely() {
        assertTrue(RailSectionsPrefs.parse(null).isEmpty())
        assertTrue(RailSectionsPrefs.parse("").isEmpty())
        assertTrue(RailSectionsPrefs.parse("not json").isEmpty())
        assertTrue(RailSectionsPrefs.parse("""{"id":"a"}""").isEmpty())
        assertTrue(RailSectionsPrefs.parse("""[{"id":"a"}, 4, null]""").isEmpty())
        // Bad items are dropped, good ones stay; duplicate ids and duplicate items collapse; open defaults on.
        val raw = """[{"id":"a","name":"A","items":[{"kind":"view","id":"teach"},{"kind":"nope","id":"z"},{"kind":"view"},{"kind":"view","id":"teach"}]},{"id":"a","name":"B"}]"""
        assertEquals(listOf(RailSection("a", "A", listOf(RailSectionItem("view", "teach")))), RailSectionsPrefs.parse(raw))
    }

    @Test
    fun recentsCountOnlyAcceptsThreeFiveTen() {
        val prefs = FakePrefs()
        RailSectionsPrefs.setRecentsCount(prefs, 5)
        assertEquals(5, RailSectionsPrefs.recentsCount(prefs))
        RailSectionsPrefs.setRecentsCount(prefs, 7)
        assertEquals(5, RailSectionsPrefs.recentsCount(prefs))
        prefs.values["allternit:rail:recents-count"] = "99"
        assertEquals(10, RailSectionsPrefs.recentsCount(prefs))
        prefs.values["allternit:rail:recents-count"] = 3
        assertEquals(3, RailSectionsPrefs.recentsCount(prefs))
        prefs.values["allternit:rail:recents-count"] = "3"
        assertEquals(3, RailSectionsPrefs.recentsCount(prefs))
    }

    @Test
    fun operations() {
        var s = RailSectionsPrefs.add(RailSectionsPrefs.add(emptyList(), "One", "a"), "", "b")
        assertEquals("New section", s[1].name)
        s = RailSectionsPrefs.rename(s, "a", "   ")
        assertEquals("One", s[0].name)
        s = RailSectionsPrefs.rename(s, "a", " Uno ")
        assertEquals("Uno", s[0].name)
        s = RailSectionsPrefs.move(s, 0, 1)
        assertEquals(listOf("b", "a"), s.map { it.id })
        assertEquals(s, RailSectionsPrefs.move(s, 0, 5))
        s = RailSectionsPrefs.addItem(s, "a", view)
        s = RailSectionsPrefs.addItem(s, "a", view)
        s = RailSectionsPrefs.addItem(s, "a", chat)
        assertEquals(listOf(view, chat), s.first { it.id == "a" }.items)
        s = RailSectionsPrefs.moveItem(s, "a", 0, 1)
        assertEquals(listOf(chat, view), s.first { it.id == "a" }.items)
        s = RailSectionsPrefs.removeItem(s, "a", chat)
        assertEquals(listOf(view), s.first { it.id == "a" }.items)
        s = RailSectionsPrefs.remove(s, "a")
        assertEquals(listOf("b"), s.map { it.id })
    }

    @Test
    fun everyViewHasPageOrOpensAci() {
        assertEquals(null, RailViews.rowId("browser", ShellMode.Home))
        assertEquals("computers", RailViews.rowId("files", ShellMode.Home))
        assertEquals("code-automations", RailViews.rowId("automation", ShellMode.Code))
        assertEquals("automation-tasks", RailViews.rowId("automation", ShellMode.Home))
        ShellIA.aciViewIds.forEach { assertTrue(it, RailViews.meta(it) != null) }
    }

    // A7 (web W3b): ACI views added straight to the rail, key allternit:rail:views, a JSON array of view ids.
    @Test
    fun railViewsShipEmptyAndRoundTripTheWebShape() {
        val prefs = FakePrefs()
        assertTrue(RailViewsPrefs.load(prefs).isEmpty())
        RailViewsPrefs.save(prefs, listOf("projects", "files"))
        assertEquals("""["projects","files"]""", prefs.values["allternit:rail:views"])
        assertEquals(listOf("projects", "files"), RailViewsPrefs.load(prefs))
    }

    @Test
    fun railViewsBadDataParsesSafely() {
        assertTrue(RailViewsPrefs.parse(null).isEmpty())
        assertTrue(RailViewsPrefs.parse("nope").isEmpty())
        assertTrue(RailViewsPrefs.parse("""{"views":["files"]}""").isEmpty())
        assertEquals(listOf("teach", "files"), RailViewsPrefs.parse("""["teach", 3, null, "nope", "files", "teach"]"""))
    }

    @Test
    fun railViewsOperations() {
        var v = RailViewsPrefs.toggle(emptyList(), "browser")
        v = RailViewsPrefs.toggle(v, "meetings")
        v = RailViewsPrefs.toggle(v, "unknown")
        assertEquals(listOf("browser", "meetings"), v)
        v = RailViewsPrefs.move(v, 0, 1)
        assertEquals(listOf("meetings", "browser"), v)
        assertEquals(v, RailViewsPrefs.move(v, 0, 9))
        v = RailViewsPrefs.toggle(v, "meetings")
        assertEquals(listOf("browser"), v)
        assertEquals(emptyList<String>(), RailViewsPrefs.remove(v, "browser"))
    }

    private class FakePrefs(val values: MutableMap<String, Any?> = mutableMapOf()) : SharedPreferences {
        override fun getAll(): MutableMap<String, *> = values
        override fun getString(key: String, defValue: String?): String? = values[key] as? String ?: defValue
        override fun getStringSet(key: String, defValues: MutableSet<String>?): MutableSet<String>? = defValues
        override fun getInt(key: String, defValue: Int): Int = values[key] as? Int ?: defValue
        override fun getLong(key: String, defValue: Long): Long = defValue
        override fun getFloat(key: String, defValue: Float): Float = defValue
        override fun getBoolean(key: String, defValue: Boolean): Boolean = defValue
        override fun contains(key: String): Boolean = values.containsKey(key)
        override fun registerOnSharedPreferenceChangeListener(listener: SharedPreferences.OnSharedPreferenceChangeListener?) = Unit
        override fun unregisterOnSharedPreferenceChangeListener(listener: SharedPreferences.OnSharedPreferenceChangeListener?) = Unit
        override fun edit(): SharedPreferences.Editor = object : SharedPreferences.Editor {
            private val pending = mutableMapOf<String, Any?>()
            override fun putString(key: String, value: String?) = apply { pending[key] = value }
            override fun putStringSet(key: String, values: MutableSet<String>?) = apply { pending[key] = values }
            override fun putInt(key: String, value: Int) = apply { pending[key] = value }
            override fun putLong(key: String, value: Long) = apply { pending[key] = value }
            override fun putFloat(key: String, value: Float) = apply { pending[key] = value }
            override fun putBoolean(key: String, value: Boolean) = apply { pending[key] = value }
            override fun remove(key: String) = apply { pending[key] = null }
            override fun clear() = apply { values.clear() }
            override fun commit(): Boolean { apply(); return true }
            override fun apply() { for ((k, v) in pending) if (v == null) values.remove(k) else values[k] = v }
        }
    }
}
