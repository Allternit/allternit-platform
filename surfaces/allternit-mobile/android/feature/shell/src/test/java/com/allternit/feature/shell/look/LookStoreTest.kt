package com.allternit.feature.shell.look

import com.allternit.core.design.LookScreen
import com.allternit.core.design.LookSurface
import java.io.File
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/** Who a look belongs to on a shared phone. */
class LookStoreTest {
    @get:Rule
    val folder = TemporaryFolder()

    private class Disk(var text: String? = null) : LookDisk {
        override fun read() = text
        override fun write(text: String?) { this.text = text }
    }

    private val disk = Disk()
    private val root by lazy { File(folder.root, "photos") }
    private val jpeg = byteArrayOf(1, 2, 3)
    private val prepared = PreparedPhoto(jpeg, 100, 50, LookTone(0.5, Rgb.Black, Rgb.White))

    /** A new process on the same phone. */
    private fun store() = LookStore(disk, LookPhotoFiles(root)) { emptyMap<String, Any>() }
    private fun LookStore.savePhoto(): String {
        val added = addPhoto(user, "me.jpg", prepared)
        setAll(lookPatch { on(true); photo(added.id) })
        return added.id
    }

    @Test
    fun anotherPersonsLookIsWipedBeforeItIsRead() {
        val id = store().run { setUser("user_a"); savePhoto() }
        val next = store()
        assertNull(next.stored)
        next.setUser("user_b")
        assertNull(next.stored)
        assertFalse(next.doc.allLook.on)
        assertNull(disk.text)
        assertNull(next.photos.get("user_a", id))
        assertNull(next.photos.get("user_b", id))
        assertTrue(root.walkTopDown().none { it.isFile })
    }

    @Test
    fun theSamePersonKeepsTheirs() {
        val id = store().run { setUser("user_a"); savePhoto() }
        val next = store()
        next.setUser("user_a")
        assertTrue(next.doc.allLook.on)
        assertArrayEquals(jpeg, next.photos.get("user_a", id))
    }

    @Test
    fun oneScreenTurnsOnByItselfAndAllOffTakesItBack() {
        val store = store().apply { setUser("user_a") }
        val home = LookScreen(LookSurface.Home, "view:home")
        store.setScreen("view:home", lookPatch { on(true); dim(30) })
        assertTrue(store.resolve(home).show)
        assertFalse(store.doc.allLook.on)
        store.setScreenOn("code:x", true)
        store.setAll(lookPatch { on(false) })
        assertFalse(store.resolve(home).show)
        assertNull(store.doc.screens["view:home"]?.get("on"))
        assertNotNull(store.doc.screens["view:home"]?.get("tune"))
        // A patch that only turned the screen on leaves nothing behind.
        assertNull(store.doc.screens["code:x"])
    }

    @Test
    fun offIsSaidOnlyWhileAllScreensIsOn() {
        val store = store().apply { setUser("user_a") }
        store.setScreenOn("view:home", false)
        assertNull(store.doc.screens["view:home"])
        store.setAll(lookPatch { on(true) })
        store.setScreenOn("view:home", false)
        assertFalse(store.resolve(LookScreen(LookSurface.Home, "view:home")).show)
    }

    @Test
    fun undoPutsBackWhatAChoiceChanged() {
        val store = store().apply { setUser("user_a") }
        store.setScreen("code:x", lookPatch { dim(20) })
        val screen = store.snapshot("view:home")
        store.setScreen("view:home", lookPatch { on(true); dim(30) })
        screen()
        assertNull(store.doc.screens["view:home"])
        assertNotNull(store.doc.screens["code:x"])
        val all = store.snapshot(null)
        store.setAll(lookPatch { on(true); dim(50) })
        all()
        assertFalse(store.doc.allLook.on)
        assertEquals(12, store.doc.allLook.tune.dim)
    }

    @Test
    fun signingOutWipes() {
        val store = store()
        store.setUser("user_a")
        val id = store.savePhoto()
        store.setUser(null)
        assertNull(store.stored)
        assertNull(disk.text)
        assertNull(store.photos.get("user_a", id))
    }

    @Test
    fun aSignedOutLookPassesToTheNextPersonWithoutUploading() {
        val store = store()
        store.setUser(null)
        val id = store.savePhoto()
        store.setUser("user_a")
        val mine = store.stored
        assertNotNull(mine)
        assertEquals("user_a", mine?.owner)
        assertFalse(mine!!.hasUnsentSettings)
        assertArrayEquals(jpeg, store.photos.get("user_a", id))
        assertNull(store.photos.get(null, id))
    }
}
