package com.allternit.feature.chat

import com.allternit.core.api.ApiCall
import com.allternit.core.api.ApiResult
import com.allternit.core.api.RuntimeProxy
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.auth.AuthState
import kotlinx.serialization.json.*

internal fun driveCitationAccount() = (AllternitAuth.state.value as? AuthState.SignedIn)?.account?.userId

/** Explicit owner GET on the original runtime. No resolver fallback, mount grant, filesystem guess or automatic paid wake. */
internal suspend fun ChatBackend.readDriveCitation(ref: DriveCitation, account: String): DriveCitationResult {
    fun refused(message: String) = DriveCitationResult.Unavailable(message)
    fun sameAccount() = driveCitationAccount() == account
    if (!sameAccount()) return refused("Sign in with the account that opened this citation.")
    if (ref.runtimeId == "local") return refused("This citation belongs to a Desktop-local runtime. Open it on that original computer; this phone cannot locate it.")
    // Read a fresh authoritative owned list; RuntimeRelay.listDevices can retain cached devices on refresh failure.
    val devices = ApiCall.executeJson(authedHttp, ApiCall.request("GET", cloudBaseUrl.newBuilder().addPathSegments("api/v1/runtime-devices").build(), null))
    if (!sameAccount()) return refused("The account changed. Close this citation and sign in with its original owner.")
    val array = ((devices as? ApiResult.Ok)?.value as? JsonObject)?.get("runtimes") as? JsonArray
        ?: return refused("The original computer's ownership could not be checked. Check your connection and retry.")
    val device = array.mapNotNull { it as? JsonObject }.firstOrNull { (it["id"] as? JsonPrimitive)?.content == ref.runtimeId }
        ?: return refused("The original computer is unavailable or does not belong to this account.")
    fun field(key: String) = (device[key] as? JsonPrimitive)?.contentOrNull
    if (field("status") !in setOf("online", "busy")) return refused("The original computer is offline. Open it yourself, then retry; this citation will not wake it.")
    // The existing general proxy can wake hosted instances. Do not send a citation read where that could incur a wake.
    if (field("runtimeType")?.lowercase() !in setOf("desktop", "local", "node", "allternit-node", "macos", "windows", "linux") || (device["wakeable"] as? JsonPrimitive)?.booleanOrNull == true)
        return refused("This source needs a wake-safe connection before it can be opened here. No computer has been woken.")
    val path = "/api/v1/drive/mounts/${driveSegment(ref.mountId)}/files/${driveSegment(ref.fileId)}/text"
    val envelope = buildJsonObject {
        put("method", "GET"); put("path", path); put("bodyEncoding", "utf8")
        putJsonObject("headers") { put("accept", "application/json") }
    }
    if (!sameAccount()) return refused("The account changed. Close this citation and use its original account.")
    val response = ApiCall.executeJson(authedHttp, ApiCall.request("POST", RuntimeProxy.url(com.allternit.core.api.ApiConfig(cloudBaseUrl = cloudBaseUrl), ref.runtimeId), envelope.toString()))
    if (!sameAccount()) return refused("The account changed. The returned text has been discarded.")
    val body = ((response as? ApiResult.Ok)?.value as? JsonObject)
        ?: return refused(when ((response as? ApiResult.HttpError)?.status) {
            401, 403 -> "This account cannot read the original source. No account has been switched."
            404 -> "The mount or file is no longer available on its original computer."
            else -> "The original source could not be read. Check the computer and connection, then retry."
        })
    val text = (body["text"] as? JsonPrimitive)?.contentOrNull ?: return refused("The runtime did not return readable text.")
    return DriveCitationVerifier.verify(ref, (body["name"] as? JsonPrimitive)?.contentOrNull ?: "File", (body["mime"] as? JsonPrimitive)?.contentOrNull.orEmpty(), text, (body["truncated"] as? JsonPrimitive)?.booleanOrNull == true)
}

private fun driveSegment(value: String) = java.net.URLEncoder.encode(value, "UTF-8").replace("+", "%20")
