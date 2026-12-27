package com.allternit.feature.bots

import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.unit.IntRect
import androidx.compose.ui.unit.IntSize
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class PointAtScreenTest {
    /** A 1280 by 800 screen on a phone 640 wide: drawn 640 by 400, 200 from the top. */
    private val shown = containRect(IntSize(640, 800), 1280, 800)

    @Test fun pictureFitsWhole() = assertEquals(Rect(0f, 200f, 640f, 600f), shown)

    @Test fun dragInAnyDirectionGivesTheSameBox() {
        val box = IntRect(200, 100, 400, 300)
        assertEquals(box, boxOnPicture(Offset(100f, 250f), Offset(200f, 350f), shown, 1280, 800, 20f))
        assertEquals(box, boxOnPicture(Offset(200f, 350f), Offset(100f, 250f), shown, 1280, 800, 20f))
    }

    @Test fun boxStaysOnThePicture() =
        assertEquals(IntRect(1200, 700, 1280, 800), boxOnPicture(Offset(600f, 550f), Offset(640f, 600f), shown, 1280, 800, 20f))

    @Test fun shortDragIsATap() = assertNull(boxOnPicture(Offset(100f, 250f), Offset(110f, 400f), shown, 1280, 800, 20f))
}
