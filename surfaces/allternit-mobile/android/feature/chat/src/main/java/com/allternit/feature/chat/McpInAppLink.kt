package com.allternit.feature.chat

import kotlinx.serialization.json.JsonObject

/** The Team board connector (contract 4e): answered in-process, first-party like the runtimes card. */
internal const val BOARD_CONNECTOR = "allternit-board"

/**
 * The runtime card and the Team board: Allternit's own apps. Their buttons skip the Allow strip (except
 * `runtime_session_respond`) and their `ui/open-link` may use the two in-app links below.
 */
internal fun AnswerAppRegion.isFirstPartyApp(): Boolean = serverId == RUNTIMES_CONNECTOR || serverId == BOARD_CONNECTOR || (serverId == DELIVERY_CONNECTOR && resourceUri == com.allternit.feature.delivery.DeliveryTracking.APP_RESOURCE_URI)

/** The two `allternit://` links a first-party card may open (GAP 2). Both stay inside Allternit. */
internal sealed interface McpInAppLink {
    /** Connect kit / connections, at that vendor pack's sign-in. */
    data class Connect(val pack: String) : McpInAppLink

    /** The chat that holds that runtime card. The id is a RUNTIME SESSION id. */
    data class RuntimeCard(val id: String) : McpInAppLink

    companion object {
        private val SHAPE = Regex("^allternit://(connect|runtime-card)/([A-Za-z0-9_-]{1,128})$", RegexOption.IGNORE_CASE)

        /**
         * `allternit://connect/<pack>` or `allternit://runtime-card/<id>`; null for anything else (a query, a fragment, a
         * port, userinfo, a second path segment, characters outside `[A-Za-z0-9_-]`) or a pack the vendor catalog does
         * not carry ([isKnownPack]).
         */
        fun parse(raw: String, isKnownPack: (String) -> Boolean): McpInAppLink? {
            val m = SHAPE.matchEntire(raw.trim()) ?: return null
            val id = m.groupValues[2]
            return when (m.groupValues[1].lowercase()) {
                "connect" -> if (isKnownPack(id)) Connect(id) else null
                else -> RuntimeCard(id)
            }
        }
    }
}

/** What a card's `runtime_session_respond` call asks the person. Built from the server's approval item, so a card cannot dress up what the tap answers. */
internal object McpRespondConfirm {
    const val TOOL = "runtime_session_respond"

    class Ask(val question: String, val detail: String, val allowLabel: String)

    /** Null when the approval is gone, not pending, a handoff (never answered in the card) or the option is unknown: then nothing is sent. */
    fun ask(arguments: JsonObject?, approval: com.allternit.feature.chat.runtimes.RuntimeApproval?, botName: String): Ask? {
        val optionId = (arguments?.get("optionId") as? kotlinx.serialization.json.JsonPrimitive)?.content.orEmpty()
        if (approval == null || approval.status != "pending" || approval.variant == "handoff" || optionId.isEmpty()) return null
        val option = approval.options.firstOrNull { it.id == optionId } ?: return null
        val what = approval.what ?: approval.detail.orEmpty()
        val verb = when (option.kind) { "deny" -> "Deny"; "approve_always" -> "Always allow"; else -> "Allow" }
        val title = approval.title?.takeIf { it.isNotEmpty() } ?: "this request"
        val asked = if (what.isEmpty()) "$botName asked." else "$botName asked:\n$what"
        return Ask("$verb: $title?", "$asked\n\nYou chose “${option.label}”. Nothing is sent until you confirm.", option.label)
    }
}
