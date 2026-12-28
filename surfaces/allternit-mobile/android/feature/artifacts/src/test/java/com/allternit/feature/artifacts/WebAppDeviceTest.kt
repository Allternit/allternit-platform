package com.allternit.feature.artifacts

import org.junit.Assert.assertArrayEquals
import org.junit.Test

class WebAppDeviceTest {
    private fun types(vararg accept: String) = pickerTypes(accept.toList()) { if (it == "pdf") "application/pdf" else null }

    @Test fun pickerFiltersOnlyByWhatItKnows() {
        assertArrayEquals(arrayOf("image/*", "application/pdf"), types("image/*,.PDF", ".pdf"))
        assertArrayEquals(arrayOf("*/*"), types(""))
        assertArrayEquals(arrayOf("*/*"), types("image/*", ".zzz"))
    }
}
