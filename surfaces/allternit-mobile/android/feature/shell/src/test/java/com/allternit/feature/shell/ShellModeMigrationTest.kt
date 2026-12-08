package com.allternit.feature.shell

import android.content.SharedPreferences
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * Shell IA 2026-12-04 step A1: Bots left the mode switcher. A saved `bots` mode migrates to Home + the Bots rail
 * (written back once); the orb and hub pick only Home · Code · ACI; closing the Bots rail returns to the picked
 * mode (O6). iOS twin: ShellSessionsStoreTests (I1).
 */
class ShellModeMigrationTest {
    @Test
    fun pickableModesAreHomeCodeAci() {
        assertEquals(listOf(ShellMode.Home, ShellMode.Code, ShellMode.Aci), ShellMode.pickable)
        // Default switcher is Home · Code (Eoj 12-05, #3799); ACI and Bots are added from Edit › Modes (#3838).
        assertEquals(listOf(ShellMode.Home, ShellMode.Code), ModeHubSpec.modes)
        assertFalse(ShellMode.Bots.isPickable)
        assertEquals(ShellIA.ShellMode.entries.map { it.id }, ShellMode.pickable.map { it.raw })
    }

    @Test
    fun migrateRawValues() {
        assertEquals(ShellModePrefs.Migrated(ShellState(ShellMode.Home, botsRail = true), writeBack = true), ShellModePrefs.migrate("bots"))
        assertEquals(ShellModePrefs.Migrated(ShellState(ShellMode.Home, botsRail = true), writeBack = true), ShellModePrefs.migrate("Bots"))
        assertEquals(ShellModePrefs.Migrated(ShellState(ShellMode.Home, botsRail = true), writeBack = true), ShellModePrefs.migrate("bot"))
        assertEquals(ShellModePrefs.Migrated(ShellState(ShellMode.Code), writeBack = false), ShellModePrefs.migrate("code"))
        assertEquals(ShellModePrefs.Migrated(ShellState(ShellMode.Aci), writeBack = false), ShellModePrefs.migrate("aci"))
        assertEquals(ShellModePrefs.Migrated(ShellState(ShellMode.Home), writeBack = false), ShellModePrefs.migrate("home"))
        assertEquals(ShellModePrefs.Migrated(ShellState(ShellMode.Home), writeBack = false), ShellModePrefs.migrate(null))
        assertEquals(ShellModePrefs.Migrated(ShellState(ShellMode.Home), writeBack = false), ShellModePrefs.migrate("nonsense"))
    }

    @Test
    fun savedBotsLoadsAsHomeWithRailAndWritesBackOnce() {
        val prefs = FakePrefs(mutableMapOf(ShellModePrefs.KEY to "bots"))
        assertEquals(ShellState(ShellMode.Home, botsRail = true), ShellModePrefs.load(prefs))
        assertEquals("home", prefs.values[ShellModePrefs.KEY])
        assertEquals(true, prefs.values[ShellModePrefs.BOTS_RAIL_KEY])
        assertEquals(1, prefs.commits)
        // The next launch reads the migrated value plainly: no second write.
        assertEquals(ShellState(ShellMode.Home, botsRail = true), ShellModePrefs.load(prefs))
        assertEquals(1, prefs.commits)
    }

    @Test
    fun savedModeAndRailRoundTrip() {
        val prefs = FakePrefs()
        assertEquals(ShellState(ShellMode.Home), ShellModePrefs.load(prefs))
        ShellModePrefs.save(prefs, ShellState(ShellMode.Code, botsRail = true))
        assertEquals(ShellState(ShellMode.Code, botsRail = true), ShellModePrefs.load(prefs))
        ShellModePrefs.save(prefs, ShellState(ShellMode.Aci))
        assertEquals(ShellState(ShellMode.Aci), ShellModePrefs.load(prefs))
        // Bots is never stored as the picked mode.
        ShellModePrefs.save(prefs, ShellState(ShellMode.Bots))
        assertEquals("home", prefs.values[ShellModePrefs.KEY])
        assertEquals(ShellState(ShellMode.Home, botsRail = true), ShellModePrefs.load(prefs))
    }

    @Test
    fun botsRailKeepsAndReturnsToPickedMode() {
        val saved = mutableListOf<ShellState>()
        val state = ShellModeState(ShellState(ShellMode.Code)) { saved += it }
        assertEquals(ShellMode.Code, state.mode)

        state.openBotsRail()
        assertTrue(state.botsRail)
        assertEquals(ShellMode.Bots, state.mode)
        assertEquals(ShellMode.Code, state.pickedMode)
        assertEquals(ShellState(ShellMode.Code, botsRail = true), saved.last())

        assertEquals(ShellMode.Code, state.closeBotsRail())
        assertFalse(state.botsRail)
        assertEquals(ShellMode.Code, state.mode)
        assertEquals(ShellState(ShellMode.Code), saved.last())
        assertNull(state.closeBotsRail())
    }

    @Test
    fun linksOpenTheRailOverHome() {
        val state = ShellModeState(ShellState(ShellMode.Aci))
        state.openBotsRail(over = ShellMode.Home)
        assertEquals(ShellMode.Bots, state.mode)
        assertEquals(ShellMode.Home, state.closeBotsRail())
    }

    @Test
    fun pickingAModeLeavesTheRail() {
        val state = ShellModeState(ShellState(ShellMode.Home, botsRail = true))
        assertEquals(ShellMode.Bots, state.mode)
        state.pick(ShellMode.Aci)
        assertFalse(state.botsRail)
        assertEquals(ShellMode.Aci, state.mode)
        // A legacy Bots pick opens the rail over the picked mode.
        state.pick(ShellMode.Bots)
        assertEquals(ShellMode.Bots, state.mode)
        assertEquals(ShellMode.Aci, state.pickedMode)
    }

    @Test
    fun initialBotsStateIsHomeWithRail() {
        val state = ShellModeState(ShellState(ShellMode.Bots))
        assertEquals(ShellMode.Home, state.pickedMode)
        assertTrue(state.botsRail)
    }

    /** In-memory SharedPreferences; counts apply/commit calls. */
    private class FakePrefs(val values: MutableMap<String, Any?> = mutableMapOf()) : SharedPreferences {
        var commits = 0

        override fun getAll(): MutableMap<String, *> = values
        override fun getString(key: String, defValue: String?): String? = values[key] as? String ?: defValue
        @Suppress("UNCHECKED_CAST")
        override fun getStringSet(key: String, defValues: MutableSet<String>?): MutableSet<String>? = values[key] as? MutableSet<String> ?: defValues
        override fun getInt(key: String, defValue: Int): Int = values[key] as? Int ?: defValue
        override fun getLong(key: String, defValue: Long): Long = values[key] as? Long ?: defValue
        override fun getFloat(key: String, defValue: Float): Float = values[key] as? Float ?: defValue
        override fun getBoolean(key: String, defValue: Boolean): Boolean = values[key] as? Boolean ?: defValue
        override fun contains(key: String): Boolean = values.containsKey(key)
        override fun registerOnSharedPreferenceChangeListener(listener: SharedPreferences.OnSharedPreferenceChangeListener?) = Unit
        override fun unregisterOnSharedPreferenceChangeListener(listener: SharedPreferences.OnSharedPreferenceChangeListener?) = Unit

        override fun edit(): SharedPreferences.Editor = object : SharedPreferences.Editor {
            private val pending = mutableMapOf<String, Any?>()
            private var clear = false
            override fun putString(key: String, value: String?): SharedPreferences.Editor = apply { pending[key] = value }
            override fun putStringSet(key: String, values: MutableSet<String>?): SharedPreferences.Editor = apply { pending[key] = values }
            override fun putInt(key: String, value: Int): SharedPreferences.Editor = apply { pending[key] = value }
            override fun putLong(key: String, value: Long): SharedPreferences.Editor = apply { pending[key] = value }
            override fun putFloat(key: String, value: Float): SharedPreferences.Editor = apply { pending[key] = value }
            override fun putBoolean(key: String, value: Boolean): SharedPreferences.Editor = apply { pending[key] = value }
            override fun remove(key: String): SharedPreferences.Editor = apply { pending[key] = null }
            override fun clear(): SharedPreferences.Editor = apply { clear = true }
            override fun commit(): Boolean { apply(); return true }
            override fun apply() {
                if (clear) values.clear()
                for ((k, v) in pending) if (v == null) values.remove(k) else values[k] = v
                commits++
            }
        }
    }
}
