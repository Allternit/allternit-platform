package com.allternit.feature.chat

import java.net.URLEncoder
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull

/**
 * An approve or deny of a held send that did not end as asked (iOS SendProblem). [message] is the computer's own
 * sentence and is shown as it is.
 */
sealed interface SendProblem {
    val message: String

    /** It did not go out. The item is still waiting unless the reloaded list says otherwise. */
    data class NotSent(override val message: String) : SendProblem
    /** It may have gone out. Never sent again by itself. */
    data class Unconfirmed(override val message: String) : SendProblem
    /** It was decided before this tap, which changed nothing. */
    data class Decided(override val message: String) : SendProblem
    /** Only the signed-in person can approve this. The item is still waiting. */
    data class PersonOnly(override val message: String) : SendProblem

    /** The item leaves the screen with its message; Approve is not offered again. */
    val isClosed: Boolean get() = this is Unconfirmed || this is Decided

    companion object {
        const val UNCLEAR = "It isn't clear whether this went out. Check before you approve it again."
    }
}

/** Null: nothing about the send went wrong, or the error is not about a send. */
fun sendProblem(r: RuntimeCall, approve: Boolean): SendProblem? = when (r) {
    is RuntimeCall.Ok -> {
        // An older computer answers 200 even when the send failed.
        val body = r.body as? JsonObject
        val send = ((body?.get("result") as? JsonObject)?.get("send") ?: body?.get("send")) as? JsonObject
        val state = (send?.get("state") as? JsonPrimitive)?.contentOrNull
        val actioned = ((body?.get("email") as? JsonObject)?.get("actioned") as? JsonPrimitive)?.booleanOrNull
        when {
            state == "unconfirmed" -> SendProblem.Unconfirmed(SendProblem.UNCLEAR)
            state != null && state != "sent" -> SendProblem.NotSent("Not sent. The channel did not take it.")
            actioned == false -> SendProblem.NotSent(if (approve) "Not sent. The mail service did not take it." else "Not denied. The mail service did not take the answer.")
            else -> null
        }
    }
    is RuntimeCall.Http -> {
        // Some refusals carry only `error`, which is then the sentence and arrives as the code.
        val said = (r.message ?: r.code?.takeIf { ' ' in it.trim() })?.takeIf { it.isNotBlank() }
        when (r.code?.lowercase()) {
            "send_failed" -> SendProblem.NotSent(said ?: "Not sent.")
            "send_unconfirmed" -> SendProblem.Unconfirmed(said ?: SendProblem.UNCLEAR)
            "already_decided" -> SendProblem.Decided(said ?: "Already handled")
            "person_required", "forbidden_caller" -> SendProblem.PersonOnly(said ?: "Only you can approve this, in the Allternit app while signed in.")
            else -> when {
                r.status == 403 && said != null -> SendProblem.PersonOnly(said)
                // A server error without an answer we know: the send may have run. A 503 with a code never started.
                approve && (r.status >= 500 || r.status == 408) && (r.status != 503 || r.code == null) -> SendProblem.Unconfirmed(SendProblem.UNCLEAR)
                else -> null
            }
        }
    }
    // The connection dropped after the request left, or the answer couldn't be read.
    is RuntimeCall.Failed -> if (approve && r.mayHaveRun) SendProblem.Unconfirmed(SendProblem.UNCLEAR) else null
    RuntimeCall.NoComputer -> null
}

/**
 * One Needs you item that is still waiting, also when it was dismissed or snoozed (`GET /api/v1/inbox/{id}`):
 * [RuntimeCall.Ok] with the item, or with JsonNull once it is decided. An older computer has no such route (404
 * without a code), so its list is read instead.
 */
suspend fun ChatBackend.waitingItem(id: String): RuntimeCall {
    val one = runtimeJson("GET", "/api/v1/inbox/" + URLEncoder.encode(id, "UTF-8").replace("+", "%20"))
    if (one is RuntimeCall.Ok) return RuntimeCall.Ok((one.body as? JsonObject)?.get("item") ?: JsonNull)
    if (one !is RuntimeCall.Http || (one.status != 404 && one.status != 405)) return one
    if (one.status == 404 && one.code != null) return RuntimeCall.Ok(JsonNull)
    val all = runtimeJson("GET", "/api/v1/inbox?scope=needs_you")
    if (all !is RuntimeCall.Ok) return all
    val rows = ((all.body as? JsonObject)?.get("needsYou") as? JsonArray).orEmpty()
    return RuntimeCall.Ok(rows.firstOrNull { ((it as? JsonObject)?.get("id") as? JsonPrimitive)?.contentOrNull == id } ?: JsonNull)
}
