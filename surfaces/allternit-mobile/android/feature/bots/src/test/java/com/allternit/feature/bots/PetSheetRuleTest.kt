package com.allternit.feature.bots

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** Bot avatar sheets: the portrait → sheet path rule and the row per state. */
class PetSheetRuleTest {
    private val web = "https://ai.allternit.com"

    @Test fun packPortraitMapsToItsSheet() {
        for (ext in listOf("webp", "png", "svg")) {
            assertEquals("$web/avatar-packs/creatures/fern-sheet.webp", PetSheet.sheetUrl("$web/avatar-packs/creatures/fern.$ext"))
        }
        assertNull(PetSheet.sheetUrl("$web/avatar-packs/creatures/fern-sheet.webp"))
        assertNull(PetSheet.sheetUrl("$web/uploads/me.png"))
    }

    @Test fun rowsMatchTheWebRowMap() {
        val states = BotAvatarState.values() // Idle Working Thinking Waiting Done Error Asleep
        assertEquals(listOf(0, 7, 8, 6, 3, 5, 9), states.map { PetSheet.row(PetSheet.Layout.PetdexV2, it).row })
        assertEquals(listOf(0, 0, 1, 7, 8, 5, 6), states.map { PetSheet.row(PetSheet.Layout.LegacyPack, it).row })
        assertEquals(listOf(0, 0, 5, 7, 2, 8, 6), states.map { PetSheet.row(PetSheet.Layout.LegacyBrawl, it).row })
    }
}
