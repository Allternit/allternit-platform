package com.allternit.feature.computer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AciHumanAskTest {
    @Test fun requestWithAskIdCarriesAppAndPicture() {
        val e = AciComputerEvent.parse(
            """{"type":"computer.human_requested","data":{"run_id":"r","reason":"Enter the code","ask_id":"a1","app":{"name":"Safari"},"picture":true}}""",
        ) as AciComputerEvent.HumanRequested
        assertEquals("a1", e.askId)
        assertEquals("Safari", e.app)
        assertTrue(e.picture)
    }

    @Test fun requestWithoutAskIdIsUnchanged() {
        val e = AciComputerEvent.parse("""{"type":"computer.human_requested","data":{"run_id":"r","reason":"x"}}""") as AciComputerEvent.HumanRequested
        assertNull(e.askId)
        assertNull(e.app)
        assertEquals(false, e.picture)
    }

    @Test fun windowChangedAndResumedCarryAskId() {
        val changed = AciComputerEvent.parse("""{"type":"computer.human_window_changed","data":{"run_id":"r","ask_id":"a1","phase":"here","app":{"name":"Mail"}}}""")
        assertEquals("a1", (changed as AciComputerEvent.HumanWindowChanged).askId)
        assertEquals("Mail", changed.app)
        val resumed = AciComputerEvent.parse("""{"type":"computer.human_resumed","data":{"run_id":"r","ask_id":"a1"}}""")
        assertEquals("a1", (resumed as AciComputerEvent.HumanResumed).askId)
    }
}
