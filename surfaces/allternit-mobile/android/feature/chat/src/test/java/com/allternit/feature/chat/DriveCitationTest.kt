package com.allternit.feature.chat

import org.junit.Assert.*
import org.junit.Test

class DriveCitationTest {
    private val hash = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    private fun ref(first: Int = 1, last: Int = 1) = DriveCitation("original-computer", "mount-id", "file-id", hash, first, last)

    @Test fun virtualLocatorRemainsDistinctFromFilesAndRejectsMalformedRanges() {
        assertEquals(ref(), DriveCitation.parse(ref().target))
        assertNull(DriveCitation.parse("file:drive:engine-id#L1-1"))
        assertNull(DriveCitation.parse(ref().target.replace("#L1-1", "#L0-1")))
        assertNull(DriveCitation.parse(ref().target.replace("#L1-1", "#L3-2")))
        assertNull(DriveCitation.parse(ref().target.replace("original-computer", "https://external.example")))
        assertEquals(emptyList<DriveCitation>(), DriveCitation.inProse("`[[cite:${ref().target}]]`"))
        assertEquals(listOf(ref()), DriveCitation.inProse("Read this [[cite:${ref().target}]]."))
    }
    @Test fun exactReturnedUtf8MatchesBeforeLineExtraction() {
        assertEquals(hash, DriveCitationVerifier.sha256("abc"))
        val unicode = ref(2, 3).copy(sha256 = "2b91b5207517322802246362358e4afc2defe4356e217d5b8d01bae8da0e9ccb")
        val result = DriveCitationVerifier.verify(unicode, "notes.txt", "text/plain", "α\r\nsecond\nthird\n", true) as DriveCitationResult.Verified
        assertEquals(2, result.firstLine)
        assertEquals(listOf("second", "third"), result.lines)
        assertTrue(result.truncated)
    }
    @Test fun changedTextNeverSilentlySubstitutesCitedLines() {
        val result = DriveCitationVerifier.verify(ref(), "notes.txt", "text/plain", "new content", false)
        assertTrue(result is DriveCitationResult.Changed)
        assertEquals("new content", (result as DriveCitationResult.Changed).latestText)
        assertTrue(DriveCitationVerifier.verify(ref(1, 2), "notes.txt", "text/plain", "abc", false) is DriveCitationResult.Unavailable)
    }
    @Test fun metadataNoticesCannotBecomeFactualCitationsEvenWithMatchingHash() {
        val text = "\"notes.pdf\" (application/pdf, 10 bytes) is metadata-only here. No document content was read. Export to UTF-8 text."
        assertTrue(DriveCitationVerifier.verify(ref().copy(sha256 = DriveCitationVerifier.sha256(text)), "notes.pdf", "application/pdf", text, false) is DriveCitationResult.Unavailable)
        assertFalse(DriveCitationVerifier.isDocumentText("Plan.gdoc", "application/vnd.google-apps.document", "pointer"))
        assertFalse(DriveCitationVerifier.isDocumentText("large.txt", "text/plain", "\"large.txt\" is 21 MB, too large to read here."))
    }
    @Test fun largeCitedRangeValidatesFullyButPreviewsOnlyFortyLines() {
        val text = "x\n".repeat(100_000)
        val citation = ref(1, 100_000).copy(sha256 = DriveCitationVerifier.sha256(text))
        val result = DriveCitationVerifier.verify(citation, "notes.txt", "text/plain", text, false) as DriveCitationResult.Verified
        assertEquals(40, result.lines.size)
        assertEquals(100_000, result.requestedLineCount)
        assertEquals(text, result.fullReturnedText)
        assertTrue(DriveCitationVerifier.verify(citation.copy(lastLine = 100_001), "notes.txt", "text/plain", text, false) is DriveCitationResult.Unavailable)
    }
}
