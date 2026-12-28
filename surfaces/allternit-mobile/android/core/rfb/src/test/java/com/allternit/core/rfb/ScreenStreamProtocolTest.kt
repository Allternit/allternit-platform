package com.allternit.core.rfb

import com.allternit.core.rfb.ScreenStreamGate.Step
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ScreenStreamProtocolTest {
    private fun packet(size: Int, version: Int = 1, flags: Int = 1, number: Long = 7) = ByteArray(size).also { b ->
        if (size > 0) b[0] = version.toByte()
        if (size > 1) b[1] = flags.toByte()
        for (i in 4..7) if (size > i) b[i] = (number shr (8 * (7 - i))).toByte()
    }

    @Test fun frameBounds() {
        for (size in 0..12) assertNull("$size bytes", ScreenStreamFrame.read(packet(size)))
        assertNull(ScreenStreamFrame.read(packet(20, version = 2)))
        assertNull(ScreenStreamFrame.read(packet(16 * 1024 * 1024 + 1)))
        assertNotNull(ScreenStreamFrame.read(packet(16 * 1024 * 1024)))
        val frame = ScreenStreamFrame.read(packet(13, number = 0xFFFFFFFEL))!!
        assertTrue(frame.keyframe)
        assertEquals(0xFFFFFFFEL, frame.number)
        assertFalse(ScreenStreamFrame.read(packet(13, flags = 2))!!.keyframe)
    }

    @Test fun messageBounds() {
        fun hello(fields: String) = ScreenStreamMessage.read("{\"type\":\"hello\",$fields}")
        assertEquals(ScreenStreamMessage.Hello(1920, 1080, false), hello("\"v\":1,\"codec\":\"h264\",\"width\":1920,\"height\":1080,\"readOnly\":false"))
        // Without a readable `readOnly` this device only watches.
        assertEquals(ScreenStreamMessage.Hello(1, 16384, true), hello("\"v\":1,\"codec\":\"h264\",\"width\":1,\"height\":16384,\"readOnly\":\"false\""))
        for (bad in listOf(
            "\"v\":2,\"codec\":\"h264\",\"width\":10,\"height\":10", "\"v\":1,\"codec\":\"hevc\",\"width\":10,\"height\":10",
            "\"v\":1,\"codec\":\"h264\",\"width\":0,\"height\":10", "\"v\":1,\"codec\":\"h264\",\"width\":10,\"height\":16385",
            "\"v\":1,\"codec\":\"h264\",\"width\":10,\"height\":99999999999", "\"v\":1,\"codec\":\"h264\",\"width\":[10],\"height\":10",
        )) assertEquals(bad, ScreenStreamMessage.Unsupported, hello(bad))
        assertNull(ScreenStreamMessage.read("{\"type\":\"screen\",\"width\":-1,\"height\":10}"))
        for (bad in listOf("", "{", "[]", "null", "{\"type\":5}", "{\"type\":\"later\"}")) assertNull(bad, ScreenStreamMessage.read(bad))
        assertNull(ScreenStreamMessage.read("{\"type\":\"bye\",\"reason\":\"" + "x".repeat(4096) + "\"}"))
        assertEquals(ScreenStreamMessage.Bye(ScreenStreamEnd.TurnedOff), ScreenStreamMessage.read("{\"type\":\"bye\",\"reason\":\"turned_off\"}"))
        assertEquals(ScreenStreamMessage.Bye(ScreenStreamEnd.Closed), ScreenStreamMessage.read("{\"type\":\"bye\",\"reason\":\"later\"}"))
    }

    @Test fun nothingShowsBeforeTheFirstKeyframe() {
        val gate = ScreenStreamGate()
        assertEquals(Step.Ask, gate.receive(5, false, 0))
        assertEquals(Step.Show, gate.receive(6, true, 10))
        assertEquals(Step.Show, gate.receive(7, false, 20))
    }

    @Test fun aGapStopsDeltasUntilAKeyframe() {
        val gate = ScreenStreamGate()
        gate.receive(1, true, 0)
        assertEquals(Step.Ask, gate.receive(3, false, 100))
        // In order again, but it builds on the frame that was lost.
        assertEquals(Step.Skip, gate.receive(4, false, 200))
        assertEquals(Step.Ask, gate.receive(5, false, 600))
        // The keyframe may itself be the frame that shows a gap.
        assertEquals(Step.Show, gate.receive(9, true, 610))
        assertEquals(Step.Show, gate.receive(10, false, 620))
    }

    @Test fun aDecoderErrorStopsDeltasUntilAKeyframe() {
        val gate = ScreenStreamGate()
        gate.receive(1, true, 0)
        assertEquals(Step.Ask, gate.broken(1_000))
        assertEquals(Step.Skip, gate.receive(2, false, 1_499))
        assertEquals(Step.Ask, gate.receive(3, false, 1_500))
        assertEquals(Step.Show, gate.receive(4, true, 1_510))
    }

    @Test fun frameNumbersWrap() {
        val gate = ScreenStreamGate()
        gate.receive(0xFFFFFFFFL, true, 0)
        assertEquals(Step.Show, gate.receive(0, false, 10))
    }
}
