package com.allternit.feature.computer

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** A6 add sheet: connect answers, runtime failures and the O5 merge read like web W7 (ssh.test.ts, ComputersTable.test.tsx). */
class AciAddComputerTest {
    private fun obj(s: String): JsonObject = Json.parseToJsonElement(s).jsonObject

    /** Regression (platform #3700 GAP): a 200 with status auth_failed was reported as success with no text. */
    @Test fun nonConnectedTwoHundredIsNotSuccessAndCarriesTheMessage() {
        val r = connectResultOf(obj("""{"id":"c1","status":"auth_failed","success":false,"message":"The server refused the key.","fingerprint":"SHA256:abc"}"""))
        assertFalse(r.success)
        assertEquals("auth_failed", r.status)
        assertEquals("The server refused the key.", r.error)
        assertEquals("SHA256:abc", r.fingerprint)
    }

    @Test fun connectedWithKeyInstalledAndHostKeyChangedFingerprints() {
        val ok = connectResultOf(obj("""{"status":"connected","success":true,"key_installed":true}"""))
        assertTrue(ok.success)
        assertTrue(ok.keyInstalled)
        assertNull(ok.error)
        val changed = connectResultOf(obj("""{"status":"host_key_changed","fingerprint":"SHA256:new","expected_fingerprint":"SHA256:old"}"""))
        assertEquals("host_key_changed", changed.status)
        assertEquals("SHA256:old", changed.expectedFingerprint)
        assertEquals("The host key is not the one seen last time, so Allternit did not sign in.", changed.error)
        assertEquals("error", connectResultOf(obj("""{"status":"disconnected"}""")).status)
    }

    @Test fun runtimeFailuresDisableLocalOnlyTilesWithTheReason() {
        val gated = runtimeFailure(404, "local_runtime_only", "Only the Allternit app on your own computer can do this.")
        assertTrue(gated.localOnly)
        assertEquals("Only the Allternit app on your own computer can do this.", gated.message)
        assertEquals(OLDER_RUNTIME_COPY, runtimeFailure(404, null, null).message)
        val busy = runtimeFailure(503, "discovery_unavailable", "This computer could not scan its local network.")
        assertFalse(busy.localOnly)
        assertEquals("This computer could not scan its local network.", busy.message)
        assertEquals("Your computer refused that (HTTP 500).", runtimeFailure(500, "internal_error", "internal_error").message)
    }

    @Test fun savedServersMergeOnceAndSkipRowsTheCloudAlreadyHas() {
        val cloud = listOfNotNull(ConsoleComputer.parse(obj("""{"id":"cloud-1","name":"Studio","status":"online","aliases":["rt-9"]}""")))
        val saved = listOf(
            """{"id":"s1","kind":"byo_vps","provider":"ssh","status":"running","name":"box","host":"box.example.com","native_id":"conn-1"}""",
            """{"id":"s2","kind":"byo_vps","provider":"ssh","status":"stopped","name":"dup","native_id":"conn-1"}""",
            """{"id":"rt-9","kind":"byo_vps","provider":"ssh","status":"running","name":"known"}""",
            """{"id":"s3","kind":"byo_vps","provider":"hetzner","status":"running","name":"not ssh"}""",
            """{"id":"s4","kind":"byo_vps","provider":"ssh","status":"deleted","name":"gone"}""",
        ).mapNotNull { savedServerRow(obj(it)) }
        val merged = mergeSavedServers(cloud, saved)
        assertEquals(listOf("cloud-1", "s1"), merged.map { it.id })
        val row = merged[1]
        assertEquals("online", row.status)
        assertEquals(SAVED_SERVER_LABEL, row.provider)
        assertEquals(SAVED_SERVER_GROUP, row.group)
        assertEquals("SSH", row.os)
        assertEquals("box.example.com", row.address)
    }
}
