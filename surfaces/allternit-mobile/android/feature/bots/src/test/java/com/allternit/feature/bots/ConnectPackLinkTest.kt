package com.allternit.feature.bots

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** `allternit://connect/<pack>` opens the Connect kit on that pack's product (GAP 47). */
class ConnectPackLinkTest {
    private val products = listOf("chatgpt", "claude-duet", "grok-bot", "muse")

    @Test fun runtimeIdIsTheProductId() {
        assertEquals(2, connectProductIndexFor(products, listOf("grok-bot")))
        assertEquals(1, connectProductIndexFor(products, listOf("claude-duet")))
    }

    @Test fun metaPrefixIsDropped() {
        assertEquals(3, connectProductIndexFor(products, listOf("meta-muse")))
    }

    @Test fun firstRuntimeThatMatchesWins() {
        assertEquals(0, connectProductIndexFor(products, listOf("chatgpt", "chatgpt-dots")))
        assertEquals(0, connectProductIndexFor(products, listOf("chatgpt-dots", "chatgpt")))
    }

    @Test fun noMatchKeepsTheList() {
        assertNull(connectProductIndexFor(products, listOf("nope")))
        assertNull(connectProductIndexFor(products, emptyList()))
    }
}
