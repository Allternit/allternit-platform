package com.allternit.feature.artifacts

import com.allternit.core.api.ApiResult
import kotlinx.coroutines.runBlocking
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class DataAccessTest {
    private fun access(read: String, write: String) = DataAccess.parse(Json.parseToJsonElement(
        """{"visibility":"people","resources":[{"id":"shared_data","enabled":true,"editable":true,"read":"$read","write":"$write","entries":1,"bytes":1,"people":null,"fields":["a"],"fields_truncated":false}]}"""))!!

    @Test fun onlyAnyoneIsOpen() {
        assertEquals(listOf(false, true), reachRules(access("invited", "anyone")).map { it.open })
    }

    @Test fun showsWhatTheServerHoldsWhenTheSecondCallFails() = runBlocking {
        val r = changeAccess(listOf("read", "write"), "owner",
            set = { action, _ -> if (action == "read") ApiResult.Ok(access("owner", "invited")) else ApiResult.HttpError(500, null, null) },
            read = { ApiResult.Ok(access("owner", "invited")) })
        assertEquals("invited", r.access?.resources?.single()?.write)
        assertNotNull(r.error)
    }

    @Test fun showsNoRulesWhenTheyCannotBeRead() = runBlocking {
        val r = changeAccess(listOf("read"), "owner", set = { _, _ -> ApiResult.HttpError(500, null, null) }, read = { ApiResult.HttpError(500, null, null) })
        assertNull(r.access)
        assertNotNull(r.error)
    }
}
