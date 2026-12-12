package com.allternit.feature.delivery

import android.util.Base64
import com.allternit.core.api.ApiCall
import com.allternit.core.api.ApiClients
import com.allternit.core.api.ApiConfig
import com.allternit.core.api.ApiResult
import com.allternit.core.auth.AllternitAuth
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.put
import java.util.UUID

/** One membership from `GET /api/v2/delivery/workspaces` (contract 7.1). */
internal data class DeliveryWorkspace(val id: String, val name: String, val brandName: String, val role: String) {
    /** `POST /intake` is owner and dispatcher only (contract 7.2). */
    val canAddOrders: Boolean get() = role == "owner" || role == "dispatcher"
}

/** One location sample for `POST /pings` (contract 7.5). */
internal data class Ping(val lat: Double, val lng: Double, val accuracyM: Double, val atMillis: Long)

internal sealed interface PingOutcome {
    data object Accepted : PingOutcome
    /** 409 not_en_route, 403, 401, 404: the server says stop, so the service stops. */
    data object Stop : PingOutcome
    /** Network, 429, 5xx: keep going, try again with the next batch. */
    data object Retry : PingOutcome
}

internal sealed interface IntakeOutcome {
    data class Draft(val orderId: String, val lowConfidence: List<String>) : IntakeOutcome
    /** 409 duplicate_order: the order exists; nothing was created. */
    data class Duplicate(val orderId: String?) : IntakeOutcome
    data class Failed(val message: String) : IntakeOutcome
}

/** The `/api/v2/delivery` routes on cloud-api, with the same bearer client the rest of the app uses. */
internal object DeliveryApi {
    private val http by lazy { ApiClients.okHttp(AllternitAuth.tokenProvider) }

    private fun url(vararg path: String) =
        ApiConfig().cloudBaseUrl.newBuilder().addPathSegments("api/v2/delivery").apply { path.forEach { addPathSegments(it) } }.build()

    private fun request(method: String, path: String, body: JsonObject?, workspaceId: String?, idempotencyKey: String? = null) =
        ApiCall.request(method, url(path), body?.toString()).newBuilder().apply {
            workspaceId?.let { header("X-Delivery-Workspace", it) }
            idempotencyKey?.let { header("Idempotency-Key", it) }
        }.build()

    suspend fun workspaces(): ApiResult<List<DeliveryWorkspace>> =
        when (val r = ApiCall.executeJson(http, request("GET", "workspaces", null, null))) {
            is ApiResult.Ok -> ApiResult.Ok(parseWorkspaces(r.value))
            is ApiResult.HttpError -> r
            is ApiResult.Network -> r
            is ApiResult.Decode -> r
        }

    internal fun parseWorkspaces(root: JsonElement): List<DeliveryWorkspace> =
        ((root as? JsonObject)?.get("workspaces") as? JsonArray).orEmpty().mapNotNull { e ->
            val o = e as? JsonObject ?: return@mapNotNull null
            val id = o.str("id") ?: return@mapNotNull null
            DeliveryWorkspace(id, o.str("name").orEmpty(), o.str("brand_name").orEmpty(), o.str("role").orEmpty())
        }

    suspend fun pings(workspaceId: String, routeId: String, stopId: String, batch: List<Ping>): PingOutcome {
        val body = buildJsonObject {
            put("route_id", routeId)
            put("stop_id", stopId)
            put("pings", buildJsonArray {
                batch.forEach { p ->
                    add(buildJsonObject {
                        put("lat", p.lat)
                        put("lng", p.lng)
                        put("accuracy_m", p.accuracyM)
                        put("at", java.time.Instant.ofEpochMilli(p.atMillis).toString())
                    })
                }
            })
        }
        return when (val r = ApiCall.executeJson(http, request("POST", "pings", body, workspaceId))) {
            is ApiResult.Ok -> PingOutcome.Accepted
            is ApiResult.HttpError -> if (r.status in listOf(401, 403, 404, 409)) PingOutcome.Stop else PingOutcome.Retry
            is ApiResult.Network -> PingOutcome.Retry
            is ApiResult.Decode -> PingOutcome.Accepted // a 2xx with an unexpected body still means the server took it
        }
    }

    /** `POST /photos` then `POST /intake` (contract 7.2): a draft order, never booked, never texted. */
    suspend fun intake(workspaceId: String, jpeg: ByteArray): IntakeOutcome {
        val photo = buildJsonObject {
            put("kind", "intake")
            put("mime", "image/jpeg")
            put("data_base64", Base64.encodeToString(jpeg, Base64.NO_WRAP))
        }
        val photoId = when (val r = ApiCall.executeJson(http, request("POST", "photos", photo, workspaceId, UUID.randomUUID().toString()))) {
            is ApiResult.Ok -> (r.value as? JsonObject)?.str("photo_id") ?: return IntakeOutcome.Failed("The photo didn't upload. Try again.")
            is ApiResult.HttpError -> return IntakeOutcome.Failed(if (r.status == 413) "That photo is too large." else "The photo didn't upload (${r.status}). Try again.")
            is ApiResult.Network -> return IntakeOutcome.Failed("No connection. Try again.")
            is ApiResult.Decode -> return IntakeOutcome.Failed("The photo didn't upload. Try again.")
        }
        val req = request("POST", "intake", buildJsonObject { put("photo_id", photoId) }, workspaceId, UUID.randomUUID().toString())
        return when (val r = ApiCall.executeJson(http, req)) {
            is ApiResult.Ok -> {
                val o = r.value as? JsonObject
                val id = o?.get("order")?.jsonObject?.str("id") ?: return IntakeOutcome.Failed("The order didn't come back. Try again.")
                val low = (o["low_confidence"] as? JsonArray).orEmpty().mapNotNull { (it as? JsonPrimitive)?.content }
                IntakeOutcome.Draft(id, low)
            }
            is ApiResult.HttpError -> when {
                r.status == 409 && r.code == "duplicate_order" -> IntakeOutcome.Duplicate(null)
                r.status == 403 -> IntakeOutcome.Failed("Only owners and dispatchers can add orders.")
                r.status == 429 -> IntakeOutcome.Failed("Too many photos at once. Wait a minute.")
                else -> IntakeOutcome.Failed("That didn't go through (${r.status}). Try again.")
            }
            is ApiResult.Network -> IntakeOutcome.Failed("No connection. Try again.")
            is ApiResult.Decode -> IntakeOutcome.Failed("The order didn't come back. Try again.")
        }
    }

    /** `GET /outbox` (contract 7.6): queued jobs, no body, no number. */
    suspend fun outbox(): ApiResult<List<OutboxJobRef>> =
        when (val r = DeliverySender.api("GET", "outbox", sender = true)) {
            is ApiResult.Ok -> ApiResult.Ok(((r.value as? JsonObject)?.get("jobs") as? JsonArray).orEmpty().mapNotNull { e ->
                val o = e as? JsonObject ?: return@mapNotNull null
                OutboxJobRef(o.str("id") ?: return@mapNotNull null, o.str("order_no_suffix").orEmpty(), o.str("expires_at").orEmpty())
            })
            is ApiResult.HttpError -> r
            is ApiResult.Network -> r
            is ApiResult.Decode -> r
        }
}

/** A queued text job as `GET /outbox` lists it. The sender executor (S15) claims it for the body and number. */
data class OutboxJobRef(val id: String, val orderNoSuffix: String, val expiresAt: String)

internal fun JsonObject.str(key: String): String? = (this[key] as? JsonPrimitive)?.takeIf { it.isString }?.content?.takeIf { it.isNotEmpty() }

internal fun JsonObject.num(key: String): Double? = (this[key] as? JsonPrimitive)?.doubleOrNull
