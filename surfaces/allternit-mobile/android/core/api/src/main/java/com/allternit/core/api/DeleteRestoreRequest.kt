package com.allternit.core.api

import kotlinx.serialization.json.*
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okio.Buffer

/** Both cloud Spaces and runtime aggregate trash expose this route; the original endpoint/transport pins its owner. */
object DeleteRestoreRequest {
    fun from(original: Request, receipt: DeleteReceipt): Request? {
        val relay = if (original.method == "POST" && original.url.encodedPath.endsWith("/proxy")) runCatching {
            val buffer = Buffer(); original.body?.writeTo(buffer)
            ApiJson.default.parseToJsonElement(buffer.readUtf8()) as? JsonObject
        }.getOrNull() else null
        val relayDelete = (relay?.get("method") as? JsonPrimitive)?.content == "DELETE"
        if (original.method != "DELETE" && !relayDelete) return null
        val path = "/api/v1/trash/${segment(receipt.kind)}/${segment(receipt.id)}/restore"
        val body: String
        val url = if (relayDelete && relay != null) {
            val headers = (relay["headers"] as? JsonObject).orEmpty() + ("content-type" to JsonPrimitive("application/json"))
            body = JsonObject(relay + mapOf("method" to JsonPrimitive("POST"), "path" to JsonPrimitive(path), "body" to JsonPrimitive("{}"), "bodyEncoding" to JsonPrimitive("utf8"), "headers" to JsonObject(headers))).toString()
            original.url
        } else {
            body = "{}"
            original.url.newBuilder().encodedPath(path).query(null).build()
        }
        // Keep the actual response request's Authorization and the same client; do not re-resolve another account/runtime.
        return original.newBuilder().url(url).removeHeader("Content-Length").removeHeader("Transfer-Encoding")
            .tag(NativeDeleteRequest::class.java, null).tag(DeferredDeleteConfirmed::class.java, null).header("Content-Type", "application/json; charset=utf-8")
            .method("POST", body.toRequestBody("application/json; charset=utf-8".toMediaType())).build()
    }
    private fun segment(s: String) = java.net.URLEncoder.encode(s, "UTF-8").replace("+", "%20")
}
