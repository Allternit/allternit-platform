package com.allternit.feature.shell

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** Shell IA 2026-12-04 contract constants (CONTRACT.md "2026-12-04 Shell IA"). */
class ShellIASpecTest {
    @Test
    fun hostParseVectors() {
        for ((input, expected) in ShellIA.hostParseVectors) {
            assertEquals(input, expected, ShellIA.parseHost(input))
        }
    }

    @Test
    fun hostParseRejectsBadPorts() {
        assertNull(ShellIA.parseHost("box:0"))
        assertNull(ShellIA.parseHost("box:65536"))
    }

    @Test
    fun viewIdsOrderAndTargets() {
        assertEquals(12, ShellIA.aciViewIds.size)
        assertEquals("browser", ShellIA.aciViewIds.first())
        assertEquals("phones", ShellIA.aciViewIds.last())
        assertEquals(ShellIA.aciViewIds.toSet(), ShellIA.aciViewTargets.keys)
    }

    @Test
    fun defaultsAndMenu() {
        assertEquals(listOf("home", "code", "aci"), ShellIA.ShellMode.values().map { it.id })
        assertEquals(listOf("browser", "computers"), ShellIA.aciDefaultBig)
        assertEquals(ShellIA.AciLayout.Grid, ShellIA.aciDefaultLayout)
        assertEquals(listOf(3, 5, 10), ShellIA.recentsOptions)
        assertEquals(10, ShellIA.RECENTS_DEFAULT)
        assertEquals(
            listOf("New chat", "New Code session", "New automation task", "New project", "New section"),
            ShellIA.newMenuItems.map { it.label },
        )
    }
}
