package com.allternit.feature.chat

import kotlin.math.roundToInt
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.doubleOrNull

/*
 * Envelope v1 additive fields (handoffs/openui-channels-2026-12-01/CONTRACT.md §1): `app`, `answerLine` and
 * `actions` on every template. Kotlin mirror of the TS names in allternit-ai `src/lib/openui/answer-contract.ts`
 * (AnswerAppRegion, AnswerAction, answerAppHeight). Cards saved before these fields decode to [AnswerExtras.None]
 * and render as before.
 */

/** The envelope's embedded MCP App (`app`). [height] is the raw value; renderers use [AnswerContract.appHeight]. */
data class AnswerAppRegion(
    val serverId: String,
    val resourceUri: String,
    val title: String,
    val toolName: String? = null,
    val toolInput: JsonObject? = null,
    val height: Double? = null,
    /** First-party cards only: the runtime id whose logo draws in the header. */
    val logoKey: String? = null,
    /** A vendor bot's avatar choice (`official` | `fighter` | `<packId>/<spriteId>`); the official icon is a corner badge when custom. */
    val avatarChoice: String? = null,
    /** The runtime id the avatar art belongs to (the fighter is per bot). */
    val runtimeId: String? = null,
)

/** One foot button (`actions[n]`). [contentHash] is set by the runtime when it stages the write, never by the model. */
data class AnswerAction(
    val id: String,
    val label: String,
    val role: String,
    val kind: String,
    val serverId: String? = null,
    val tool: String? = null,
    val args: JsonObject? = null,
    val contentHash: String? = null,
)

/** What the additive fields add to a card. */
data class AnswerExtras(
    val app: AnswerAppRegion? = null,
    val answerLine: String? = null,
    val actions: List<AnswerAction> = emptyList(),
) {
    /** True when the card draws a tail (app region, answer line or buttons). */
    val hasTail: Boolean get() = app != null || answerLine != null || actions.isNotEmpty()

    companion object {
        val None = AnswerExtras()
    }
}

/** The shared limits (CONTRACT §2) and the decoder. One number everywhere. */
object AnswerContract {
    const val APP_HEIGHT_MIN = 160
    const val APP_HEIGHT_MAX = 480
    const val APP_HEIGHT_DEFAULT = 280
    const val MAX_ACTIONS = 4
    const val MAX_PRIMARY_ACTIONS = 1
    const val MAX_ACTION_LABEL_CHARS = 40
    const val MAX_ANSWER_LINE_CHARS = 240
    const val MAX_APP_TITLE_CHARS = 240
    const val MAX_RESOURCE_URI_CHARS = 2048

    val ROLES = setOf("primary", "later", "dismiss", "edit", "open")
    val KINDS = setOf("mutation", "reply", "inbox")

    private val SERVER_ID = Regex("^[a-zA-Z0-9_][a-zA-Z0-9._:-]{0,127}$")
    private val TOOL_NAME = Regex("^[a-zA-Z0-9_][a-zA-Z0-9._/-]{0,127}$")
    private val ACTION_ID = Regex("^[a-z][a-z0-9_]{0,39}$")
    private val RESOURCE_URI = Regex("^ui://\\S+$")

    /** The app region's height in dp (CSS px on web): absent or not a number = 280, always within 160–480 (TS answerAppHeight). */
    fun appHeight(height: Double?): Int {
        if (height == null || height.isNaN() || height.isInfinite()) return APP_HEIGHT_DEFAULT
        // JS Math.round: halves round up (toward +infinity).
        val rounded = kotlin.math.floor(height + 0.5)
        return rounded.coerceIn(APP_HEIGHT_MIN.toDouble(), APP_HEIGHT_MAX.toDouble()).roundToInt()
    }

    fun appHeight(app: AnswerAppRegion?): Int = appHeight(app?.height)

    /** Reads `app`, `answerLine` and `actions` off an envelope. Anything malformed is left out, never the whole card. */
    fun decode(card: JsonObject): AnswerExtras {
        val app = (card["app"] as? JsonObject)?.let(::decodeApp)
        val line = card.str("answerLine")?.trim()?.takeIf { it.isNotEmpty() }?.take(MAX_ANSWER_LINE_CHARS)
        val actions = decodeActions(card["actions"] as? JsonArray)
        if (app == null && line == null && actions.isEmpty()) return AnswerExtras.None
        return AnswerExtras(app, line, actions)
    }

    fun decodeApp(o: JsonObject): AnswerAppRegion? {
        val serverId = o.str("serverId")?.takeIf { SERVER_ID.matches(it) } ?: return null
        val uri = o.str("resourceUri")?.takeIf { it.length <= MAX_RESOURCE_URI_CHARS && RESOURCE_URI.matches(it) } ?: return null
        val title = o.str("title")?.trim()?.takeIf { it.isNotEmpty() }?.take(MAX_APP_TITLE_CHARS) ?: return null
        val height = (o["height"] as? JsonPrimitive)?.takeIf { !it.isString }?.doubleOrNull
        return AnswerAppRegion(
            serverId = serverId,
            resourceUri = uri,
            title = title,
            toolName = o.str("toolName")?.takeIf { TOOL_NAME.matches(it) },
            toolInput = o["toolInput"] as? JsonObject,
            height = height,
        )
    }

    /**
     * The contract's action rules applied as a filter: at most 4, unique ids, known role and kind, a `mutation`
     * names `serverId` and `tool`, only a `mutation` keeps `tool`/`args`, and a second `primary` is dropped
     * (iOS AnswerCardModels does the same).
     */
    fun decodeActions(arr: JsonArray?): List<AnswerAction> {
        if (arr == null) return emptyList()
        val seen = HashSet<String>()
        var primarySeen = false
        val out = ArrayList<AnswerAction>()
        for (e in arr) {
            if (out.size >= MAX_ACTIONS) break
            val o = e as? JsonObject ?: continue
            val id = o.str("id")?.takeIf { ACTION_ID.matches(it) } ?: continue
            val label = o.str("label")?.trim()?.takeIf { it.isNotEmpty() }?.take(MAX_ACTION_LABEL_CHARS) ?: continue
            val role = o.str("role")?.takeIf { it in ROLES } ?: continue
            val kind = o.str("kind")?.takeIf { it in KINDS } ?: continue
            if (role == "primary" && primarySeen) continue
            if (id in seen) continue
            val mutation = kind == "mutation"
            val serverId = o.str("serverId")?.takeIf { SERVER_ID.matches(it) }
            val tool = if (mutation) o.str("tool")?.takeIf { TOOL_NAME.matches(it) } else null
            if (mutation && (serverId == null || tool == null)) continue
            seen += id
            if (role == "primary") primarySeen = true
            out += AnswerAction(
                id = id,
                label = label,
                role = role,
                kind = kind,
                serverId = serverId,
                tool = tool,
                args = if (mutation) o["args"] as? JsonObject else null,
                contentHash = o.str("contentHash")?.takeIf { it.length in 1..128 },
            )
        }
        return out
    }

    /**
     * The foot's buttons (web `cardActions`): the envelope order with the primary one last (rightmost); only the
     * first `primary` is styled primary.
     */
    fun footButtons(actions: List<AnswerAction>): List<Pair<AnswerAction, Boolean>> {
        var primarySeen = false
        val shown = actions.take(MAX_ACTIONS).map { a ->
            val primary = a.role == "primary" && !primarySeen
            if (primary) primarySeen = true
            a to primary
        }
        return shown.filter { !it.second } + shown.filter { it.second }
    }
}
