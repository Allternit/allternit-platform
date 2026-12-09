package com.allternit.core.api

import org.junit.Assert.*
import org.junit.Test

class DeleteReceiptTest {
    private val receipt = """{"id":"artifact-file-UUID","kind":"file","name":"notes.md","deleted_at":"2026-12-08T12:00:00Z","undo_until":"2026-12-08T12:00:10Z","purge_at":"2027-01-07T12:00:00Z"}"""
    @Test fun artifactFileUndoUsesReceiptIdentityAndBoundedWindow() {
        val parsed = DeleteReceipt.parse(receipt)!!
        assertEquals("artifact-file-UUID", parsed.id)
        assertEquals("file", parsed.kind)
        assertEquals(10_000L, parsed.windowMillis)
        assertEquals(10_000L, DeleteReceipt.parse(receipt.replace("12:00:10Z", "12:01:10Z"))!!.windowMillis)
    }
    @Test fun legacyNoContentAndIncompleteSuccessCannotInventUndo() {
        listOf("", "null", "{}", "{\"deleted\":true}", receipt.replace("\"purge_at\"", "\"unrecognized\""), receipt.replace("\"file\"", "\"api_key\""), receipt.replace("12:00:10Z", "11:00:00Z")).forEach { assertNull(it, DeleteReceipt.parse(it)) }
    }
    @Test fun numericTimestampsKeepTheServerWindow() {
        assertEquals(10_000L, DeleteReceipt.parse("""{"id":"p","kind":"project","deleted_at":1800000000,"undo_until":1800000010,"purge_at":1802592000}""")!!.windowMillis)
    }
}
