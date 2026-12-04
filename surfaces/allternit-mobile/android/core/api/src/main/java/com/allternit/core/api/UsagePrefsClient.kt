package com.allternit.core.api

import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import okhttp3.HttpUrl
import okhttp3.OkHttpClient

/** The three account switches (CONTRACT section 4 and 10). [newsletter] is opt-in, off until chosen. */
data class UsagePrefs(val shareUsage: Boolean = true, val tipsEmail: Boolean = true, val newsletter: Boolean = false)

/** `GET` and `PUT {cloud}/api/v1/me/usage-prefs`. A PUT carries only the key that changed and answers the full shape. */
class UsagePrefsClient(private val okHttp: OkHttpClient, private val cloudBaseUrl: HttpUrl) {
    private fun url() = cloudBaseUrl.newBuilder().addPathSegments("api/v1/me/usage-prefs").build()

    private fun parse(v: JsonElement?): UsagePrefs? {
        val o = v as? JsonObject ?: return null
        fun b(k: String, d: Boolean) = (o[k] as? JsonPrimitive)?.booleanOrNull ?: d
        return UsagePrefs(b("share_usage", true), b("tips_email", true), b("newsletter", false))
    }

    /** Null when the read failed. */
    suspend fun read(): UsagePrefs? =
        (ApiCall.execute(okHttp, ApiJson.default, ApiCall.request("GET", url(), null), JsonElement.serializer()) as? ApiResult.Ok)?.value.let(::parse)

    /** The saved prefs, or null when the server refused (the caller reverts its switch). */
    suspend fun write(key: String, on: Boolean): UsagePrefs? {
        val body = JsonObject(mapOf(key to JsonPrimitive(on))).toString()
        val r = ApiCall.execute(okHttp, ApiJson.default, ApiCall.request("PUT", url(), body), JsonElement.serializer())
        return (r as? ApiResult.Ok)?.value.let(::parse)
    }
}
