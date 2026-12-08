package com.allternit.core.api

import kotlinx.serialization.json.*
import okhttp3.Request
import okio.Buffer
import org.junit.Assert.*
import org.junit.Test

class DeleteRestoreRequestTest {
    private val receipt = DeleteReceipt("returned-space-id", "space", "Team", 10_000)
    @Test fun directCloudSpaceUsesTheRealGenericSpaceRestoreRouteAndPinnedOwner() {
        val original = Request.Builder().url("https://cloud.example/api/v1/spaces/request-alias?unused=1")
            .header("Authorization", "Bearer test-space-owner").tag(NativeDeleteRequest::class.java, NativeDeleteRequest()).delete().build()
        val restore = DeleteRestoreRequest.from(original, receipt)!!
        assertEquals("https://cloud.example/api/v1/trash/space/returned-space-id/restore", restore.url.toString())
        assertEquals("POST", restore.method)
        assertNull(restore.tag(NativeDeleteRequest::class.java))
        assertEquals("Bearer test-space-owner", restore.header("Authorization"))
        assertEquals("DELETE", original.method)
    }
    @Test fun relayedDeletePinsOriginalRuntimeAndAuthWhileUsingReturnedKindAndId() {
        val original = ApiCall.request("POST", okhttp3.HttpUrl.Builder().scheme("https").host("cloud.example").addPathSegments("api/v1/runtime-devices/original-computer/proxy").build(),
            """{"method":"DELETE","path":"/api/v1/content-artifacts/art/files/notes.md","headers":{"accept":"application/json"},"bodyEncoding":"utf8"}""")
            .newBuilder().header("Authorization", "Bearer test-runtime-owner").build()
        val restore = DeleteRestoreRequest.from(original, receipt.copy(id = "actual-file-uuid", kind = "file"))!!
        assertEquals(original.url, restore.url)
        assertEquals("Bearer test-runtime-owner", restore.header("Authorization"))
        val buffer = Buffer(); restore.body!!.writeTo(buffer)
        val envelope = ApiJson.default.parseToJsonElement(buffer.readUtf8()).jsonObject
        assertEquals("POST", envelope["method"]!!.jsonPrimitive.content)
        assertEquals("/api/v1/trash/file/actual-file-uuid/restore", envelope["path"]!!.jsonPrimitive.content)
        assertEquals("{}", envelope["body"]!!.jsonPrimitive.content)
    }
    @Test fun aNonDeletionCannotProduceARestoreRequest() {
        assertNull(DeleteRestoreRequest.from(Request.Builder().url("https://cloud.example/api/v1/spaces").get().build(), receipt))
    }
}
