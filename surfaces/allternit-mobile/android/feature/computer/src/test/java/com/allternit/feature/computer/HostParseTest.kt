package com.allternit.feature.computer

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** The six contract vectors (web parse-host.test.ts, iOS HostParseTests) plus the same edges. */
class HostParseTest {
    @Test fun hasTheSixContractVectors() {
        assertEquals(7, HostParse.VECTORS.size)
    }

    @Test fun contractVectors() {
        for ((input, expected) in HostParse.VECTORS) assertEquals(input, expected, HostParse.parse(input))
    }

    @Test fun trimsAroundTheInput() {
        assertEquals(HostParse.Parsed("eoj", "box", 22), HostParse.parse("  eoj@box  "))
    }

    @Test fun rejectsOutOfRangePortsEmptyInputAndBareUser() {
        assertNull(HostParse.parse("a@b:99999"))
        assertNull(HostParse.parse("a@b:0"))
        assertNull(HostParse.parse(""))
        assertNull(HostParse.parse("eoj@"))
    }

    @Test fun hostForApiDropsIpv6Brackets() {
        assertEquals("fe80::1", HostParse.hostForApi("[fe80::1]"))
        assertEquals("box.local", HostParse.hostForApi("box.local"))
    }

    @Test fun formatReadsBackThroughParse() {
        assertEquals("nas.local", HostParse.format(null, "nas.local", 22))
        assertEquals("admin@nas.local:2222", HostParse.format("admin", "nas.local", 2222))
        val v6 = HostParse.format("ops", "fe80::1", 2200)
        assertEquals("ops@[fe80::1]:2200", v6)
        assertEquals(HostParse.Parsed("ops", "[fe80::1]", 2200), HostParse.parse(v6))
    }
}
