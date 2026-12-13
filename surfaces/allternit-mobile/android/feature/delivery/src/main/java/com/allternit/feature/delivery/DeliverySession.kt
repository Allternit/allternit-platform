package com.allternit.feature.delivery

import com.allternit.core.api.*
import com.allternit.core.auth.AllternitAuth
import kotlinx.serialization.json.*

/** First-party host transport. Tokens never enter the app document or model context. */
object DeliverySession {
    var workspace: String? = null
    private val http by lazy { ApiClients.okHttp(AllternitAuth.tokenProvider) }
    suspend fun workspaces(): List<Pair<String, String>> = when (val r = DeliveryApi.workspaces()) {
        is ApiResult.Ok -> r.value.map { it.id to it.name }
        else -> throw IllegalStateException("Couldn't load delivery workspaces. Check sign-in and connection.")
    }
    suspend fun call(method: String, params: JsonObject?, humanReview: Boolean = false): JsonElement {
        if (workspace == null) workspace = workspaces().singleOrNull()?.first
        if (method == "tools/call" && params?.str("name") == "delivery_approve_texts") require(humanReview) { "Native review required" }
        val token = AllternitAuth.tokenProvider.bearerToken() ?: throw IllegalStateException("Sign in to Delivery.")
        val url = ApiConfig().cloudBaseUrl.newBuilder().addPathSegments("mcp/delivery").build()
        val request = ApiCall.request("POST", url, buildJsonObject {
            put("jsonrpc", "2.0"); put("id", 1); put("method", method); if (params != null) put("params", params)
        }.toString()).newBuilder().header("Authorization", "Bearer $token").apply {
            workspace?.let { header("X-Delivery-Workspace", it) }
            if (humanReview) header("X-Allternit-Human-Proof", token)
        }.build()
        return when (val r = ApiCall.executeJson(http, request)) {
            is ApiResult.Ok -> {
                val root = r.value.jsonObject
                if (root["error"] != null) throw IllegalStateException("Delivery refused the request. Reload and review again.")
                val result = root["result"] ?: throw IllegalStateException("Delivery returned an unreadable reply.")
                if (method == "tools/call" && params?.str("name") == "delivery_bootstrap") {
                    val output = result as? JsonObject
                    val data = output?.get("structuredContent") as? JsonObject
                    if (output?.get("isError") != JsonPrimitive(true)) (data?.get("workspace") as? JsonObject)?.str("id")?.let { workspace = it }
                }
                result
            }
            else -> throw IllegalStateException("Delivery refused the request. Check sign-in, workspace and connection.")
        }
    }
    suspend fun serviceSummary(ws: String, order: String): String {
        require(workspace == ws && DeliveryLinks.appUrl(ws, order) != null)
        val reply = call("tools/call", buildJsonObject {
            put("name", "delivery_service")
            put("arguments", buildJsonObject {
                put("workspace_id", ws)
                put("order_id", order)
                put("op", "service_summary")
            })
        }).jsonObject
        require(workspace == ws && reply["isError"] != JsonPrimitive(true))
        val data = reply.getValue("structuredContent").jsonObject
        val status = data.getValue("status").jsonPrimitive
        require(status.isString && Regex("[A-Za-z][A-Za-z0-9_-]{0,47}").matches(status.content))
        val estimate = data["estimate"] as? JsonObject
        fun price(key: String) = (estimate?.get(key) as? JsonPrimitive)
            ?.takeUnless { it.isString }?.longOrNull?.takeIf { it >= 0 }
            ?.let { java.text.NumberFormat.getCurrencyInstance(java.util.Locale.US).format(java.math.BigDecimal.valueOf(it, 2)) }
        val approved = price("approved_cents")
        val low = price("low_cents")
        val high = price("high_cents")
        return buildString {
            append(status.content.replace('_', ' '))
            appendLine()
            append(when {
                approved != null -> "Approved quote · $approved"
                low != null && high != null -> "Estimate · $low–$high"
                else -> "Quote pending review"
            })
            (data["media"] as? JsonArray)?.let { append("\nFiles · ${it.size}") }
        }
    }

    /** Native location consent is bound to a current assigned stop, never iframe claims alone. */
    suspend fun requireLocationStop(ws: String, route: String, stop: String) {
        require(workspace == ws) { "Choose this workspace before sharing location." }
        val user = (AllternitAuth.state.value as? com.allternit.core.auth.AuthState.SignedIn)?.account?.userId
            ?: error("Sign in before sharing location.")
        val result = call("tools/call", buildJsonObject { put("name", "delivery_today"); put("arguments", buildJsonObject { put("workspace_id", ws) }) }) as? JsonObject
            ?: error("Couldn't check the current route.")
        require(result["isError"] != JsonPrimitive(true))
        val data = result["structuredContent"] as? JsonObject ?: error("Couldn't check the current route.")
        val card = (data["routes"] as? JsonArray).orEmpty().mapNotNull { it as? JsonObject }.firstOrNull {
            val r = it["route"] as? JsonObject
            r != null && r.str("id") == route && r.str("status") == "started" && (r["driver_ids"] as? JsonArray).orEmpty().any { id -> (id as? JsonPrimitive)?.content == user }
        } ?: error("You are not driving this active route.")
        require((card["stops"] as? JsonArray).orEmpty().any { item ->
            val st = item as? JsonObject
            st != null && st.str("id") == stop && st.str("status") == "en_route"
        }) { "This stop is no longer en route." }
    }

    /** Exact server snapshots for a trusted native confirmation, never iframe-supplied wording. */
    suspend fun review(approvals: JsonArray): String {
        require(approvals.size in 1..100)
        val ws = workspace ?: throw IllegalStateException("Choose a delivery workspace first.")
        val out = mutableListOf<String>()
        for (entry in approvals) {
            val a = entry.jsonObject
            val id = a.str("message_id") ?: error("Missing message")
            val hash = a.str("body_hash") ?: error("Missing exact text hash")
            require(Regex("[a-zA-Z0-9_-]+").matches(id))
            val url = ApiConfig().cloudBaseUrl.newBuilder().addPathSegments("api/v2/delivery/messages").addPathSegment(id).build()
            val request = ApiCall.request("GET", url, null).newBuilder().header("X-Delivery-Workspace", ws).build()
            val r = ApiCall.executeJson(http, request)
            val hold = (r as? ApiResult.Ok<JsonElement>)?.value as? JsonObject ?: error("Couldn't load the current text. Reopen review.")
            require(hold.str("body_hash") == hash && hold.str("status") == "held" && hold["blocked"]?.let { it != JsonNull } != true)
            require(java.time.Instant.parse(hold.str("expires_at")).isAfter(java.time.Instant.now()))
            val to = hold.str("recipient_e164") ?: error("No exact recipient available")
            val body = hold.str("body") ?: error("No exact text available")
            out += "To: $to\n$body\nHash: ${hold.str("body_hash")}"
        }
        return out.joinToString("\n\n")
    }
}
