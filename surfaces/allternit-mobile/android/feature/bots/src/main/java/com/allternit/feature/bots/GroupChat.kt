package com.allternit.feature.bots

import com.allternit.feature.artifacts.LibraryNewPill
import com.allternit.core.api.gen.AttachmentRef
import android.content.Context
import com.allternit.feature.bots.rooms.AgentPick
import com.allternit.feature.bots.rooms.RoomAgentsSection
import com.allternit.feature.bots.rooms.RoomCards
import com.allternit.feature.bots.rooms.RoomDefaults
import com.allternit.feature.bots.rooms.RoomResult
import com.allternit.feature.bots.rooms.RoomRowsAfter
import com.allternit.feature.bots.rooms.RoomRowsBefore
import com.allternit.feature.bots.rooms.RoomsStore
import com.allternit.feature.bots.rooms.matchingRooms
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGesturesAfterLongPress
import androidx.compose.ui.layout.LayoutCoordinates
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiJson
import com.allternit.core.api.gen.AgentChatRequest
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.auth.AuthState
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.EmptyBox
import com.allternit.core.design.GlassPill
import com.allternit.core.design.ProvideDockScroll
import com.allternit.core.design.SectionLabel
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.FriendlyErrorMessage
import com.allternit.core.design.Haptics
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.layout.height
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.input.nestedscroll.NestedScrollConnection
import androidx.compose.ui.input.nestedscroll.NestedScrollSource
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.Role
import com.allternit.feature.chat.TailFollow
import com.allternit.core.stream.ChatStreamEvent
import com.allternit.feature.artifacts.LibraryField
import com.allternit.feature.artifacts.LibraryIconButton
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.artifacts.str
import com.allternit.feature.chat.ChatBackend
import com.allternit.feature.chat.RelayPick
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.transformWhile
import kotlinx.coroutines.withTimeoutOrNull
import com.allternit.core.api.launchDeleteBound as launch
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonObject
import java.time.Instant
import java.time.ZoneId
import java.time.format.DateTimeFormatter
import java.util.Locale
import java.util.UUID
import kotlin.math.roundToInt

// -----------------------------------------------------------------------------
// Group chats (iOS Features/Bots/GroupChatViews.swift + VendorGroupTurn.swift;
// allternit-ai GroupsListView.tsx, GroupChatView.tsx, GroupStage.tsx). Rooms
// persist through `/api/v1/bot-groups`; member turns run on this device the way
// the web's group-chat-turn-runner does: each responding bot answers in a
// short-lived agent session, sees the room history, may "(pass)", and may
// @mention another member into the next round. Bots on another vendor answer
// through their own connection on one standing thread per room.
// -----------------------------------------------------------------------------

/** One member of a room (iOS GroupChatMember). */
data class GroupMember(val botId: String, val displayName: String, val handle: String, val source: String, val providerId: String?) {
    fun json(): JsonObject = buildJsonObject {
        put("botId", botId); put("displayName", displayName); put("handle", handle); put("source", source); put("providerId", providerId)
    }

    companion object {
        fun from(o: JsonObject): GroupMember? {
            val id = o.str("botId") ?: return null
            val name = o.str("displayName") ?: "Bot"
            return GroupMember(id, name, o.str("handle") ?: BotModeStore.slugify(name), o.str("source") ?: "native", o.str("providerId"))
        }
    }
}

/** One line of a room's log (iOS GroupChatMessage). [from] is "user" or "bot". */
data class GroupMessage(val id: String, val from: String, val botId: String?, val displayName: String?, val text: String, val timestamp: String, val threadId: String?) {
    fun json(): JsonObject = buildJsonObject {
        put("id", id); put("from", from); put("botId", botId); put("displayName", displayName); put("text", text); put("timestamp", timestamp); put("threadId", threadId)
    }

    companion object {
        fun from(o: JsonObject): GroupMessage? = GroupMessage(
            o.str("id") ?: return null, o.str("from") ?: "bot", o.str("botId"), o.str("displayName"), o.str("text").orEmpty(), o.str("timestamp").orEmpty(), o.str("threadId"),
        )
    }
}

/** A room as the app uses it (iOS BotGroupChat), decoded from the server's BotGroupRecord. */
data class GroupRoom(
    val id: String,
    val name: String,
    val image: String?,
    val members: List<GroupMember>,
    val log: List<GroupMessage>,
    val createdAt: String,
    val updatedAt: String,
) {
    /** The roster row (members, the latest line). */
    fun summary(): BotGroupChat {
        val last = log.lastOrNull()
        val who = last?.let { if (it.from == "user") "You" else it.displayName ?: "Bot" }
        return BotGroupChat(id, name, members.map { it.botId }, members.map { it.displayName }, last?.let { "$who: ${it.text}" }, updatedAt, this)
    }

    /** The wire record: members and the last 80 lines as JSON text (snake_case keys). */
    fun record(): JsonObject = buildJsonObject {
        put("id", id); put("name", name); put("image", image)
        put("members_json", JsonArray(members.map { it.json() }).toString())
        put("log_json", JsonArray(log.takeLast(80).map { it.json() }).toString())
        put("created_at", createdAt); put("updated_at", updatedAt)
    }

    fun appending(m: GroupMessage) = copy(log = log + m, updatedAt = m.timestamp)

    companion object {
        fun now(): String = Instant.now().toString()

        private fun parseList(text: String?): List<JsonObject> =
            runCatching { ApiJson.default.parseToJsonElement(text ?: "[]") as? JsonArray }.getOrNull()?.mapNotNull { it as? JsonObject }.orEmpty()

        fun fromRecord(o: JsonObject): GroupRoom? {
            val id = o.str("id") ?: return null
            return GroupRoom(
                id, o.str("name") ?: "Group", o.str("image"),
                parseList(o.str("members_json")).mapNotNull { GroupMember.from(it) },
                parseList(o.str("log_json")).mapNotNull { GroupMessage.from(it) },
                o.str("created_at").orEmpty(), o.str("updated_at").orEmpty(),
            )
        }
    }
}

// MARK: - One bot turn (iOS AgentChatClient createSession + sendMessageStream)

/** Runs one agent turn through the relay and returns the reply text (group members, Edit with chat). */
internal object BotTurn {
    /** The computer the turn runs on, or why there is none. */
    suspend fun runtime(backend: ChatBackend): BotsResult<String> = when (val pick = backend.relay.resolve()) {
        is RelayPick.Computer -> BotsResult.Ok(pick.runtimeId)
        RelayPick.NoComputer -> BotsResult.Failed("Connect a computer so your bots can answer.")
        RelayPick.Unreachable -> BotsResult.Failed("Your computer isn't answering. Open Allternit Desktop or wake your cloud computer.")
        is RelayPick.Failed -> BotsResult.Failed(pick.message)
    }

    suspend fun session(backend: ChatBackend, name: String, agentId: String, agentName: String): BotsResult<String> =
        when (val r = backend.createSession(name = name, originSurface = "chat", agentId = agentId, agentName = agentName, agentModeId = null, permissionMode = null, sessionMode = "agent")) {
            is com.allternit.core.api.ApiResult.Ok -> BotsResult.Ok(r.value.id)
            else -> BotsResult.Failed("Couldn't start a session for $agentName.")
        }

    /** Streams the reply; [onText] gets the text so far. A stop keeps what came in. */
    suspend fun stream(
        backend: ChatBackend,
        runtimeId: String,
        sessionId: String,
        agentId: String,
        text: String,
        systemPrompt: String?,
        isCancelled: () -> Boolean,
        onText: (String) -> Unit = {},
        attachments: List<AttachmentRef> = emptyList(),
    ): BotsResult<String> {
        val out = StringBuilder()
        var failure: String? = null
        try {
            backend.streamTurn(runtimeId, AgentChatRequest(chatId = sessionId, message = text, agentId = agentId, systemPrompt = systemPrompt, attachments = attachments.ifEmpty { null }))
                .transformWhile { e -> emit(e); !e.isTerminal && !isCancelled() }
                .collect { e ->
                    when (e) {
                        is ChatStreamEvent.TextDelta -> { out.append(e.text); onText(out.toString()) }
                        is ChatStreamEvent.Failed -> failure = FriendlyErrorMessage.from(e.message ?: e.code ?: "The reply didn't finish")
                        else -> Unit
                    }
                }
        } catch (c: CancellationException) {
            throw c
        } catch (t: Throwable) {
            failure = FriendlyErrorMessage.from(t.message ?: "network error")
        }
        val f = failure
        return if (f != null && out.isEmpty()) BotsResult.Failed(f) else BotsResult.Ok(out.toString())
    }
}

// MARK: - Vendor members (iOS VendorGroupTurn)

/** A bot's execution binding: "vendor" bots answer through their own connection. */
internal data class ExecutionBinding(val botId: String, val type: String, val vendor: String?, val externalAgentName: String?) {
    val isVendor get() = type == "vendor"
}

internal object VendorGroupTurn {
    private const val PENDING_TIMEOUT_MS = 150_000L
    private const val POLL_MS = 2_000L
    private const val ROOM_THREADS = "allternit-group-vendor-threads"
    private val cache = mutableMapOf<String, ExecutionBinding?>()
    private var bulkAt = 0L

    private fun binding(o: JsonObject?): ExecutionBinding? = o?.let {
        ExecutionBinding(it.str("botId").orEmpty(), it.str("type") ?: "allternit", it.str("vendor"), it.str("externalAgentName"))
    }

    /** Cached per launch; refreshed in bulk at most every 30 s. */
    suspend fun binding(botId: String): ExecutionBinding? {
        if (cache.containsKey(botId)) return cache[botId]
        if (System.currentTimeMillis() - bulkAt > 30_000) {
            val list = BotsApi.fetch("gateway/execution-bindings", "load bot connections").orNull() as? JsonObject
            if (list != null) {
                bulkAt = System.currentTimeMillis()
                (list["bindings"] as? JsonArray)?.mapNotNull { binding(it as? JsonObject) }?.filter { it.botId.isNotEmpty() }?.forEach { cache[it.botId] = it }
                if (!cache.containsKey(botId)) cache[botId] = null
                return cache[botId]
            }
        }
        val env = BotsApi.fetch("gateway/bots/${BotsApi.esc(botId)}/execution-binding", "load the bot connection").orNull() as? JsonObject
        return binding(env?.get("binding") as? JsonObject).also { cache[botId] = it }
    }

    fun invalidate() { cache.clear(); bulkAt = 0 }

    suspend fun vendorBound(members: List<GroupMember>): Set<String> =
        members.filter { it.source == "vendor" || binding(it.botId)?.isVendor == true }.map { it.botId }.toSet()

    /** Which bots run on another vendor, with the vendor's name for "Runs on …" (iOS GroupVendorLabels). */
    suspend fun labels(botIds: List<String>): Map<String, String> = botIds.mapNotNull { id ->
        val b = binding(id)?.takeIf { it.isVendor } ?: return@mapNotNull null
        id to (b.externalAgentName ?: b.vendor?.split('-')?.joinToString(" ") { w -> w.replaceFirstChar { it.uppercase() } } ?: "another service")
    }.toMap()

    private fun remembered(context: Context, room: String, botId: String): String? =
        context.getSharedPreferences(ROOM_THREADS, Context.MODE_PRIVATE).getString("$room|$botId", null)

    private fun remember(context: Context, threadId: String, room: String, botId: String) =
        context.getSharedPreferences(ROOM_THREADS, Context.MODE_PRIVATE).edit().putString("$room|$botId", threadId).apply()

    /** The room's standing thread for this bot: this device's, else another device's, else a new one. */
    private suspend fun roomThread(context: Context, room: GroupRoom, m: GroupMember): BotsResult<Pair<String, String>> {
        remembered(context, room.id, m.botId)?.let { known ->
            val sid = ((BotsApi.fetch("threads/${BotsApi.esc(known)}", "load the room thread").orNull() as? JsonObject)?.get("thread") as? JsonObject)?.str("currentSessionId")
            if (sid != null) return BotsResult.Ok(known to sid)
        }
        val title = "#${room.name}"
        val list = (BotsApi.fetch("threads?botId=${BotsApi.esc(m.botId)}", "load threads").orNull() as? JsonObject)?.get("threads") as? JsonArray
        list?.mapNotNull { it as? JsonObject }?.firstOrNull { it.str("title") == title && it.str("createdBy") == "group" && it.str("currentSessionId") != null }?.let { t ->
            val id = t.str("id").orEmpty()
            remember(context, id, room.id, m.botId)
            return BotsResult.Ok(id to t.str("currentSessionId").orEmpty())
        }
        val body = buildJsonObject {
            put("botId", m.botId); put("title", title); put("kind", "standing"); put("objective", "Group chat \"${room.name}\""); put("createdBy", "group")
        }
        return when (val r = BotsApi.call("POST", "threads", body, "start ${m.displayName}'s room thread")) {
            is BotsResult.Ok -> {
                val t = (r.value as? JsonObject)?.get("thread") as? JsonObject
                val sid = t?.str("currentSessionId")
                val id = t?.str("id")
                if (sid == null || id == null) BotsResult.Failed("No session for ${m.displayName}'s room thread")
                else { remember(context, id, room.id, m.botId); BotsResult.Ok(id to sid) }
            }
            is BotsResult.Failed -> r
        }
    }

    private fun obj(e: JsonElement?) = e as? JsonObject
    private fun s(e: JsonElement?) = (e as? JsonPrimitive)?.contentOrNull

    private fun correlation(e: JsonObject): String? {
        val inner = obj(e["event"]) ?: obj(e["payload"])
        return s(e["correlationId"]) ?: s(e["correlation_id"]) ?: s(inner?.get("correlationId")) ?: s(inner?.get("correlation_id"))
    }

    private fun reply(e: JsonObject): String? {
        val inner = obj(e["event"]) ?: e
        if ((s(inner["type"]) ?: s(e["type"])) != "agent.message.completed") return null
        val payload = obj(inner["payload"]) ?: obj(e["payload"])
        return s(payload?.get("reply")) ?: s(payload?.get("text")) ?: s(inner["content"])
    }

    private suspend fun awaitPending(threadId: String, correlationId: String, isCancelled: () -> Boolean): String? {
        val deadline = System.currentTimeMillis() + PENDING_TIMEOUT_MS
        var cursor: String? = null
        while (System.currentTimeMillis() < deadline) {
            if (isCancelled()) return null
            BotsApi.call("POST", "threads/${BotsApi.esc(threadId)}/gateway/sync", JsonObject(emptyMap()), "sync")
            val after = cursor?.let { "?after=${BotsApi.esc(it)}" }.orEmpty()
            (BotsApi.fetch("threads/${BotsApi.esc(threadId)}/events$after", "read the thread").orNull() as? JsonObject)?.let { page ->
                (page["events"] as? JsonArray)?.mapNotNull { it as? JsonObject }?.forEach { e -> if (correlation(e) == correlationId) reply(e)?.let { return it } }
                cursor = (page["cursor"] as? JsonPrimitive)?.contentOrNull?.let { c -> c.toDoubleOrNull()?.toLong()?.toString() ?: c } ?: cursor
            }
            delay(POLL_MS)
        }
        return null
    }

    /** One vendor member turn: text, or nothing plus why (needs approval, signed out, timed out). */
    suspend fun run(context: Context, room: GroupRoom, m: GroupMember, prompt: String, attachments: List<AttachmentRef>, isCancelled: () -> Boolean): Pair<String?, String?> {
        val correlationId = "room-${room.id}-${m.botId}-${System.currentTimeMillis()}-${UUID.randomUUID().toString().take(6)}"
        val thread = when (val t = roomThread(context, room, m)) {
            is BotsResult.Ok -> t.value
            is BotsResult.Failed -> return null to "${m.displayName} couldn't be reached."
        }
        val body = buildJsonObject { put("text", prompt); BotAttachments.addTo(this, attachments); putJsonObject("metadata") { put("correlationId", correlationId) } }
        val first = when (val r = BotsApi.call("POST", "agent-sessions/${BotsApi.esc(thread.second)}/messages", body, "ask ${m.displayName}")) {
            is BotsResult.Ok -> r.value as? JsonObject
            is BotsResult.Failed -> return null to when (r.status) {
                428 -> "${m.displayName} needs your approval in its chat."
                409 -> "${m.displayName} needs attention: ${r.message}"
                else -> "${m.displayName} couldn't be reached."
            }
        }
        val pending = (obj(first?.get("metadata"))?.get("pending") as? JsonPrimitive)?.contentOrNull == "true"
        var text = if (pending) null else first?.str("content")?.trim()
        if (text.isNullOrEmpty()) text = awaitPending(thread.first, correlationId, isCancelled)?.trim()
        BotsApi.call("POST", "threads/${BotsApi.esc(thread.first)}/gateway/sync", JsonObject(emptyMap()), "sync")
        if (text.isNullOrEmpty()) return null to (if (isCancelled()) null else "${m.displayName} didn't answer in time.")
        if (text.lowercase() in GroupTurnRunner.PASS) return null to null
        return text to null
    }
}

// MARK: - Turn runner (lib/bots/group-chat-turn-runner.ts, native subset)

internal class GroupTurnRunner(private val context: Context, private val backend: ChatBackend) {
    data class Outcome(val replies: Int, val cancelled: Boolean, val problems: List<String>)

    @Volatile private var cancelled = false
    fun cancel() { cancelled = true }

    suspend fun run(start: GroupRoom, userText: String, attachments: List<AttachmentRef>, bots: List<BotRecord>, onSpeaker: (String?) -> Unit, onReply: (GroupRoom) -> Unit): Outcome {
        val owner = signedIn()
        var room = start
        var replies = 0
        var responders = responders(userText, room.members)
        val all = mutableListOf<GroupMessage>()
        val problems = mutableListOf<String>()
        val vendorBound = VendorGroupTurn.vendorBound(room.members)
        var runtimeId: String? = null
        try {
            for (round in 0 until MAX_ROUNDS) {
                if (responders.isEmpty() || cancelled) break
                val roundReplies = mutableListOf<GroupMessage>()
                for (m in responders) {
                    if (cancelled || replies >= MAX_PER_SEND) continue
                    val answer: String? = if (m.botId in vendorBound) {
                        onSpeaker(m.botId)
                        val (text, problem) = VendorGroupTurn.run(context, room, m, prompt(m, room, userText), attachments) { cancelled }
                        problem?.let { problems.add(it) }
                        text
                    } else {
                        val bot = bots.firstOrNull { it.id == m.botId } ?: continue
                        val rid = runtimeId ?: when (val r = BotTurn.runtime(backend)) {
                            is BotsResult.Ok -> r.value.also { runtimeId = it }
                            is BotsResult.Failed -> { problems.add(r.message); return Outcome(replies, cancelled, problems.distinct()) }
                        }
                        onSpeaker(m.botId)
                        reply(rid, m, bot, room, userText, attachments)
                    }
                    val text = answer ?: continue
                    val msg = GroupMessage(UUID.randomUUID().toString(), "bot", m.botId, m.displayName, text, GroupRoom.now(), null)
                    room = room.appending(msg)
                    roundReplies.add(msg)
                    all.add(msg)
                    replies++
                    onReply(room)
                }
                // Only members @mentioned by this round's replies go again.
                val named = roundReplies.flatMap { mentions(it.text) }.toSet()
                responders = if (named.isEmpty()) emptyList() else room.members.filter { it.handle.lowercase() in named || it.displayName.lowercase() in named }
            }
        } finally {
            onSpeaker(null)
            // Someone else signed in meanwhile: these words are not for their bots.
            if (signedIn() == owner) rememberRound(room, userText, all)
        }
        return Outcome(replies, cancelled, problems.distinct())
    }

    private suspend fun reply(runtimeId: String, m: GroupMember, bot: BotRecord, room: GroupRoom, userText: String, attachments: List<AttachmentRef>): String? {
        val system = listOf("You are ${m.displayName}. You must ALWAYS identify yourself as ${m.displayName}.", bot.systemPrompt.orEmpty()).filter { it.isNotEmpty() }.joinToString("\n\n")
        val sid = BotTurn.session(backend, m.displayName, bot.id, m.displayName).orNull() ?: return null
        try {
            val text = BotTurn.stream(backend, runtimeId, sid, bot.id, prompt(m, room, userText), system, { cancelled }, attachments = attachments).orNull()?.trim().orEmpty()
            return if (text.isEmpty() || text.lowercase() in PASS) null else text
        } finally {
            backend.deleteSession(sid)
        }
    }

    /** Each member that took part keeps one memory of the round, so its main chat knows (group-chat-memory.ts). */
    private suspend fun rememberRound(room: GroupRoom, userText: String, replies: List<GroupMessage>) {
        if (replies.isEmpty()) return
        room.members.forEach { m ->
            val line = roundMemory(room, m, userText, replies) ?: return@forEach
            BotsApi.call("POST", "cowork/memory", buildJsonObject { put("bot", m.botId); put("content", line); put("type", "group-chat"); put("source", "group-chat") }, "remember the round")
        }
    }

    companion object {
        const val MAX_ROUNDS = 3
        const val MAX_PER_SEND = 10
        const val MAX_HISTORY = 30
        val PASS = setOf("(pass)", "pass", "pass.")

        /** The member's turn prompt: who's in the room, the recent log, what the user said (buildMemberHistory). */
        fun prompt(m: GroupMember, room: GroupRoom, userText: String): String = listOf(
            "You are ${m.displayName}, a member of the group chat \"${room.name}\".",
            "Other members in this room: ${room.members.joinToString(", ") { it.displayName }}.",
            "",
            "Recent conversation:",
            room.log.takeLast(MAX_HISTORY).joinToString("\n") { "${it.displayName ?: "User"}: ${it.text}" },
            "",
            "The user said: $userText",
            "",
            "Reply briefly as ${m.displayName}, or say \"(pass)\" to stay silent.",
            "You may @mention another member to pull them into the next round.",
            "Escalate to @user if a real human judgment is needed.",
        ).joinToString("\n")

        fun mentions(text: String): List<String> = text.split(Regex("\\s+")).mapNotNull { w ->
            if (!w.startsWith("@")) return@mapNotNull null
            val name = w.drop(1).takeWhile { it.isLetterOrDigit() || it == '_' || it == '-' }
            name.lowercase().takeIf { it.isNotEmpty() }
        }

        fun responders(userText: String, members: List<GroupMember>): List<GroupMember> {
            val named = mentions(userText).toSet()
            if (named.isEmpty() || "everyone" in named || "all" in named) return members
            val picked = members.filter { it.handle.lowercase() in named || it.displayName.lowercase() in named || it.botId.lowercase() in named }
            return picked.ifEmpty { members }
        }

        fun roundMemory(room: GroupRoom, m: GroupMember, userText: String, replies: List<GroupMessage>, now: Instant = Instant.now()): String? {
            fun clip(t: String, max: Int): String { val x = t.split(Regex("\\s+")).filter { it.isNotEmpty() }.joinToString(" "); return if (x.length > max) x.take(max - 1) + "…" else x }
            fun addresses(t: String): Boolean { val l = t.lowercase(); return "@${m.handle.lowercase()}" in l || "@${m.displayName.lowercase()}" in l }
            val own = replies.filter { it.botId == m.botId }.map { it.text }
            val asks = replies.filter { it.botId != m.botId && addresses(it.text) }.map { "${it.displayName ?: "A member"} asked you: \"${clip(it.text, 220)}\"" }
            if (own.isEmpty() && asks.isEmpty()) return null
            val stamp = DateTimeFormatter.ofPattern("MMM d, h:mm a", Locale.US).withZone(ZoneId.systemDefault()).format(now)
            return (listOf(
                "Group chat \"#${room.name}\" ($stamp).",
                "Your user said: \"${clip(userText, 220)}\"",
                if (own.isEmpty()) "" else "You said: \"${clip(own.joinToString(" "), 260)}\"",
            ) + asks).filter { it.isNotEmpty() }.joinToString(" ")
        }
    }
}

private fun signedIn(): String? = (AllternitAuth.state.value as? AuthState.SignedIn)?.account?.userId

/** Why words did not go into a room. Nothing was posted. [reason] is null when a file did not upload, and [words] say it plainly. */
class GroupNotSaid(val reason: Reason?, val words: String) {
    /** The names the 3D office knows (`said`, COMPANY-FEED.md). */
    enum class Reason(val id: String) { Room("room"), Rights("rights"), TooLong("long"), Empty("empty"), Busy("busy"), Offline("offline") }
}

/**
 * Words for a room, sent as the person who is signed in, and the bots' answers to them (iOS GroupChatRounds). The room's own
 * message box and the 3D office both send through here, so a room has one round at a time and it goes on when its page closes.
 * Main thread only.
 */
internal object GroupChatRounds {
    private data class Round(val runner: GroupTurnRunner, val room: GroupRoom, val speaker: String? = null)

    /** How long the words may take to reach the account, and the look whether they did. */
    private const val SENDING = 15_000L
    private const val LOOKING = 5_000L
    private val offline = GroupNotSaid(GroupNotSaid.Reason.Offline, "That did not send. Check your connection and try again.")
    private val gone = GroupNotSaid(GroupNotSaid.Reason.Room, "That room is not here any more.")

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    /** By person and room: two people can each have a room with the same id. */
    private val rounds = mutableStateMapOf<String, Round>()
    private val problems = mutableStateMapOf<String, String>()

    private fun keyOf(room: String) = "${signedIn()}:$room"

    fun isRunning(room: String): Boolean = keyOf(room) in rounds
    fun speaker(room: String): String? = rounds[keyOf(room)]?.speaker
    fun problem(room: String): String? = problems[keyOf(room)]
    /** The room with what was said in the round that is on, which the account may not have yet. */
    fun room(id: String): GroupRoom? = rounds[keyOf(id)]?.room
    fun stop(room: String) { rounds[keyOf(room)]?.runner?.cancel() }

    /**
     * Comes back when the words are in the room (null), or when they are not there and won't be; the answers come after.
     * [files] uploads what goes with them. Leaving the page does not stop it.
     */
    suspend fun say(
        store: BotModeStore, backend: ChatBackend, id: String, raw: String,
        files: suspend () -> BotsResult<List<AttachmentRef>> = { BotsResult.Ok(emptyList()) },
    ): GroupNotSaid? = scope.async { send(GroupTurnRunner(store.context.applicationContext, backend), store, id, raw.trim(), files) }.await()

    private suspend fun send(runner: GroupTurnRunner, store: BotModeStore, id: String, text: String, files: suspend () -> BotsResult<List<AttachmentRef>>): GroupNotSaid? {
        if (text.isEmpty()) return GroupNotSaid(GroupNotSaid.Reason.Empty, "Write something first.")
        val room = store.group(id) ?: return gone
        val key = keyOf(id)
        if (key in rounds) return GroupNotSaid(GroupNotSaid.Reason.Busy, "The bots are still answering. Send it when they are done.")
        problems.remove(key)
        rounds[key] = Round(runner, room)
        fun refuse(no: GroupNotSaid): GroupNotSaid { rounds.remove(key); problems[key] = no.words; return no }
        if (room.members.none { store.bot(it.botId) != null }) return refuse(GroupNotSaid(GroupNotSaid.Reason.Rights, "The bots in this room are not here any more."))
        val refs = try {
            when (val up = files()) { is BotsResult.Ok -> up.value; is BotsResult.Failed -> return refuse(GroupNotSaid(null, up.message)) }
        } catch (e: CancellationException) { return refuse(offline) }
        // It may have changed while the files went up.
        val before = store.group(id) ?: return refuse(gone)
        val line = GroupMessage(UUID.randomUUID().toString(), "user", null, "You", text, GroupRoom.now(), null)
        val start = before.appending(line)
        rounds[key] = Round(runner, start)
        store.putGroup(start)
        if (!post(start, line.id)) { store.putGroup(before); return refuse(offline) }
        scope.launch { answer(key, runner, store, start, text, refs) }
        return null
    }

    /** Saves the room in the account. A call the network stack drops counts as one that failed. */
    private suspend fun post(room: GroupRoom, line: String): Boolean {
        val saved = runCatching { withTimeoutOrNull(SENDING) { BotsApi.saveGroup(room) } }.getOrNull()
        if (saved is BotsResult.Ok) return true
        // The answer can get lost on the way back, so the account says whether the words are there.
        val all = runCatching { withTimeoutOrNull(LOOKING) { BotsApi.listGroups() } }.getOrNull()?.orNull()
        return all?.firstOrNull { it.id == room.id }?.room?.log.orEmpty().any { it.id == line }
    }

    private suspend fun answer(key: String, runner: GroupTurnRunner, store: BotModeStore, start: GroupRoom, text: String, refs: List<AttachmentRef>) {
        val owner = signedIn()
        fun update(change: (Round) -> Round) { rounds[key]?.let { rounds[key] = change(it) } }
        val out = try {
            runner.run(
                start, text, refs, store.bots,
                onSpeaker = { who -> update { it.copy(speaker = who) } },
                onReply = { updated ->
                    // Someone else signed in meanwhile: this room is not theirs.
                    if (signedIn() != owner) runner.cancel()
                    else { update { it.copy(room = updated) }; scope.launch { store.saveGroup(updated) } }
                },
            )
        } finally { rounds.remove(key) }
        if (out.problems.isNotEmpty()) problems[key] = out.problems.joinToString("\n")
        else if (out.replies == 0 && !out.cancelled) problems[key] = "Nobody answered. Check that the members' brains are set up."
    }
}

// MARK: - Screens

private val GROUP_PALETTE = listOf("#a78bfa", "#f472b6", "#fb923c", "#4ade80", "#60a5fa", "#facc15", "#2dd4bf", "#f87171")

@Composable
private fun MemberFace(store: BotModeStore, botId: String, size: androidx.compose.ui.unit.Dp, live: Boolean = false) {
    val bot = store.bot(botId)
    if (bot != null) BotAvatar(bot, size, live = live) else AgentIdenticon(botId, size)
}

/** A row that slides left to show Delete (iOS swipeActions). */
@Composable
private fun SwipeDeleteRow(testTag: String, onDelete: () -> Unit, content: @Composable () -> Unit) {
    val scope = rememberCoroutineScope()
    val offset = remember { Animatable(0f) }
    val reveal = 88f * LocalContext.current.resources.displayMetrics.density
    Box(Modifier.fillMaxWidth()) {
        Box(Modifier.matchParentSize().background(AllternitStatic.StatusError), contentAlignment = Alignment.CenterEnd) {
            com.allternit.core.design.HoldButton("Hold to delete", "${testTag}Delete", Modifier.width(88.dp), danger = true) { scope.launch { offset.animateTo(0f) }; onDelete() }
        }
        Box(
            Modifier.offset { IntOffset(offset.value.roundToInt(), 0) }.background(AllternitTheme.colors.bgPanel).pointerInput(Unit) {
                detectHorizontalDragGestures(
                    onDragEnd = { scope.launch { offset.animateTo(if (offset.value < -reveal / 2) -reveal else 0f) } },
                    onHorizontalDrag = { _, d -> scope.launch { offset.snapTo((offset.value + d).coerceIn(-reveal, 0f)) } },
                )
            },
        ) { content() }
    }
}

/**
 * Press feedback that watches the pointer without consuming it, so the child's own click still
 * fires: scales to [scale] while a finger is down, on a quick spring.
 */
@Composable
internal fun Modifier.observedPressScale(scale: Float): Modifier {
    var pressed by remember { mutableStateOf(false) }
    val s by androidx.compose.animation.core.animateFloatAsState(
        if (pressed) scale else 1f,
        androidx.compose.animation.core.spring(dampingRatio = 0.5f, stiffness = 600f),
        label = "observedPress",
    )
    return this
        .pointerInput(Unit) {
            awaitPointerEventScope {
                while (true) {
                    val e = awaitPointerEvent(androidx.compose.ui.input.pointer.PointerEventPass.Initial)
                    pressed = e.changes.any { it.pressed }
                }
            }
        }
        .graphicsLayer { scaleX = s; scaleY = s }
}

/** Group chats (iOS GroupsListView): the open rooms, search, New group chat, swipe to delete. */
@Composable
internal fun GroupsListScreen(store: BotModeStore, nav: BotNavigator) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var creating by remember { mutableStateOf(false) }
    var query by remember { mutableStateOf("") }
    var loading by remember { mutableStateOf(store.groups.isEmpty()) }
    var error by remember { mutableStateOf<String?>(null) }
    var confirmDelete by remember { mutableStateOf<BotGroupChat?>(null) }
    suspend fun load() {
        loading = true
        when (val r = BotsApi.listGroups()) { is BotsResult.Ok -> { store.refreshGroups(); error = null }; is BotsResult.Failed -> error = r.message }
        loading = false
    }
    LaunchedEffect(Unit) { load() }
    LaunchedEffect(Unit) { RoomsStore.refresh() }
    var searching by remember { mutableStateOf(false) }
    var filterOpen by remember { mutableStateOf(false) }
    var botFilter by remember { mutableStateOf<String?>(null) }
    val ctx = androidx.compose.ui.platform.LocalContext.current
    var layout by remember { mutableStateOf(if (ctx.getSharedPreferences("allternit_bots", Context.MODE_PRIVATE).getString("groups-layout", "list") == "grid") RosterLayout.Grid else RosterLayout.List) }
    val q = query.trim().lowercase()
    val shown = store.groups.filter { (q.isEmpty() || it.name.lowercase().contains(q)) && (botFilter == null || botFilter in it.memberIds) }
    val scroll = rememberScrollState()
    val rooms = matchingRooms(q, botFilter)
    val groupTimes = shown.map { it.updatedAt }
    val none = store.groups.isEmpty() && RoomsStore.rooms.isEmpty()
    Box(Modifier.fillMaxSize()) {
    ProvideDockScroll(scroll) {
    BotScreen("Group chats", nav, testTag = "groupsListScreen", trailing = {
        LibraryIconButton(com.allternit.core.design.R.drawable.ph_magnifying_glass, "Search group chats", "groupsSearchOpen") { searching = !searching; if (!searching) query = "" }
        com.allternit.feature.artifacts.LibraryFilterMenu(
            open = filterOpen, onOpenChange = { filterOpen = it }, label = "Filter group chats", testTag = "groupsFilter", dot = botFilter != null,
        ) {
            com.allternit.feature.artifacts.LibraryFilterTitle("Bot")
            com.allternit.feature.artifacts.LibraryFilterRow("All bots", com.allternit.core.design.R.drawable.ph_users_three, botFilter == null, "groupsBotAll") { botFilter = null }
            store.bots.forEach { b -> com.allternit.feature.artifacts.LibraryFilterRow(b.displayName, com.allternit.core.design.R.drawable.ph_user, botFilter == b.id, "groupsBot${b.id}") { botFilter = b.id } }
        }
        com.allternit.feature.artifacts.LayoutCycleButton(listOf(RosterLayout.List, RosterLayout.Grid), layout, { it.label }, tag = "groupsLayoutCycle", onPick = {
            layout = it
            ctx.getSharedPreferences("allternit_bots", Context.MODE_PRIVATE).edit().putString("groups-layout", it.raw).apply()
        })
        LibraryIconButton(com.allternit.core.design.R.drawable.ph_plus, "New group chat", "groupsNew") { creating = true }
    }, dock = true) {
        Column(Modifier.fillMaxSize().verticalScroll(scroll).padding(top = 8.dp, bottom = 80.dp)) {
            if (searching) {
                Box(Modifier.padding(horizontal = 16.dp)) { LibraryField("", query, "Search group chats", "groupsSearch") { query = it } }
                Gap(8.dp)
            }
            // Rooms keep the list non-empty, so a failed group load has to say so itself.
            if (!none && store.groups.isEmpty()) error?.let { ErrorLine(it) }
            if (none && !loading && error == null) {
                EmptyBox("No group chats yet.", "Pick two or more bots and start a room.", Modifier.padding(horizontal = 16.dp).testTag("groupsEmptyNew"), onClick = { creating = true }, art = com.allternit.core.design.EmptyArtKind.Envelope)
            } else if (!ListState(loading && none, error, none, "Couldn't load group chats", "No group chats yet.") { scope.launch { load() } }) {
                val live = if (q.isEmpty() && botFilter == null) shown.filter { GroupChatRounds.isRunning(it.id) } else emptyList()
                if (live.isNotEmpty()) {
                    SectionLabel("IN SESSION", Modifier.padding(horizontal = 20.dp))
                    live.forEach { g ->
                        Row(Modifier.padding(horizontal = 16.dp).padding(bottom = 8.dp).fillMaxWidth().clip(RoundedCornerShape(20.dp)).background(c.fillNeutral).clickable { nav.open(BotRoute.Group(g.id)) }.testTag("groupLive${g.id}").padding(horizontal = 16.dp, vertical = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            GroupFaces(store, g.memberIds, 26.dp)
                            Text("# ${g.name}", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                            Box(Modifier.size(7.dp).clip(CircleShape).background(AllternitStatic.StatusSuccess))
                            Text("In session", color = c.textSecondary, fontSize = 12.sp)
                        }
                    }
                    SectionLabel("GROUP CHATS", Modifier.padding(horizontal = 20.dp))
                }
                if (layout == RosterLayout.Grid) {
                    shown.chunked(2).forEach { pair ->
                        Row(Modifier.padding(horizontal = 16.dp, vertical = 5.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            pair.forEach { g ->
                                Column(Modifier.weight(1f).clip(RoundedCornerShape(20.dp)).background(c.bgPanel).border(BorderStroke(1.dp, c.borderSubtle), RoundedCornerShape(20.dp)).clickable { nav.open(BotRoute.Group(g.id)) }.testTag("groupRow${g.id}").padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                    GroupFaces(store, g.memberIds, 26.dp)
                                    Text("# ${g.name}", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                    Text(g.lastLine ?: "${g.memberIds.size} bots", color = c.textSecondary, fontSize = 13.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
                                }
                            }
                            if (pair.size == 1) Box(Modifier.weight(1f))
                        }
                    }
                    RoomCards(rooms, nav)
                } else Column(Modifier.padding(horizontal = 16.dp).fillMaxWidth().clip(RoundedCornerShape(20.dp)).background(c.bgPanel).border(BorderStroke(1.dp, c.borderSubtle), RoundedCornerShape(20.dp))) {
                    shown.forEachIndexed { i, g ->
                        RoomRowsBefore(rooms, groupTimes, i, nav)
                        SwipeDeleteRow("groupRow${g.id}", onDelete = { confirmDelete = g }) {
                            Row(Modifier.fillMaxWidth().observedPressScale(0.98f).clickable { nav.open(BotRoute.Group(g.id)) }.testTag("groupRow${g.id}").padding(horizontal = 16.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                                GroupFaces(store, g.memberIds, 26.dp)
                                Column(Modifier.weight(1f)) {
                                    Text("# ${g.name}", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                    Text(g.lastLine ?: "${g.memberIds.size} bots", color = c.textSecondary, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                }
                                Text(botTimeShort(g.updatedAt), color = c.textTertiary, fontSize = 12.sp)
                            }
                        }
                        if (i < shown.lastIndex) Hairline()
                    }
                    RoomRowsAfter(rooms, groupTimes, nav)
                }
            }
        }
    }
    }
    LibraryNewPill("New group chat", "groupsNewPill", hidden = false) { creating = true }
    }
    if (creating) NewGroupChatSheet(store, onDismiss = { creating = false }, onCreatedRoom = { creating = false; nav.open(BotRoute.AgentRoom(it)) }) { room -> creating = false; nav.open(BotRoute.Group(room.id)) }
    confirmDelete?.let { g ->
        ConfirmSheet("Delete # ${g.name}?", "The room and its messages are deleted on every device. The bots stay.", "Delete", "groupDeleteConfirm", onDismiss = { confirmDelete = null }) {
            confirmDelete = null
            scope.launch { val r = store.deleteGroup(g.id); if (r is BotsResult.Failed) error = r.message }
        }
    }
}

/**
 * A vertical rail of the room's bots on the right edge. Drag a finger along it: the face under the finger
 * grows, its neighbours ease back, and the bot's name shows to the left. Release and it settles. Reduced
 * motion (animator scale 0) skips the spring and the fade; the magnify still follows the finger.
 */
@Composable
private fun GroupScrubRail(store: BotModeStore, members: List<GroupMember>, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    val ctx = LocalContext.current
    val reduce = remember(ctx) { android.provider.Settings.Global.getFloat(ctx.contentResolver, android.provider.Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f }
    val density = androidx.compose.ui.platform.LocalDensity.current
    val slot = 34.dp
    val slotPx = with(density) { slot.toPx() }
    var focus by remember { mutableStateOf<Float?>(null) }
    val shown by androidx.compose.animation.core.animateFloatAsState(
        if (focus != null) 1f else 0f,
        if (reduce) tween(0) else androidx.compose.animation.core.spring(dampingRatio = 0.7f, stiffness = 500f),
        label = "railFocus",
    )
    val label = focus?.let { members.getOrNull(it.roundToInt().coerceIn(0, members.lastIndex)) }
    Row(modifier.padding(end = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        if (label != null) {
            Text(
                label.displayName, color = c.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis,
                modifier = Modifier.padding(end = 8.dp).widthIn(max = 140.dp).background(c.bgPanel, RoundedCornerShape(10.dp)).border(BorderStroke(1.dp, c.borderSubtle), RoundedCornerShape(10.dp))
                    .padding(horizontal = 8.dp, vertical = 4.dp).testTag("groupRailLabel"),
            )
        }
        Column(
            Modifier.semantics { contentDescription = "Bots in this room. Drag to magnify." }.testTag("groupScrubRail")
                .pointerInput(members.size) {
                    detectVerticalDragGestures(
                        onDragStart = { o -> focus = (o.y / slotPx - 0.5f).coerceIn(0f, members.lastIndex.toFloat()) },
                        onDragEnd = { focus = null },
                        onDragCancel = { focus = null },
                        onVerticalDrag = { change, _ -> focus = (change.position.y / slotPx - 0.5f).coerceIn(0f, members.lastIndex.toFloat()) },
                    )
                },
        ) {
            members.forEachIndexed { i, m ->
                val near = focus?.let { f -> (1f - kotlin.math.abs(f - i) / 1.6f).coerceAtLeast(0f) } ?: 0f
                val scale = 1f + 0.55f * near * shown.coerceAtLeast(near.coerceAtMost(1f))
                Box(Modifier.size(slot), contentAlignment = Alignment.Center) {
                    Box(Modifier.graphicsLayer { scaleX = scale; scaleY = scale; translationX = -(scale - 1f) * 10.dp.toPx() }.clip(CircleShape).border(BorderStroke(1.5.dp, c.bgPanel), CircleShape)) {
                        MemberFace(store, m.botId, 26.dp)
                    }
                }
            }
        }
    }
}

/** Up to four overlapping faces (iOS GroupAvatarStack). */
@Composable
private fun GroupFaces(store: BotModeStore, ids: List<String>, size: androidx.compose.ui.unit.Dp) {
    Box(Modifier.width(size + (size * 0.55f) * (ids.take(4).size - 1).coerceAtLeast(0))) {
        ids.take(4).forEachIndexed { i, id ->
            Box(Modifier.offset(x = size * 0.55f * i).clip(CircleShape).border(BorderStroke(1.5.dp, AllternitTheme.colors.bgPanel), CircleShape)) { MemberFace(store, id, size) }
        }
    }
}

/** Topic chips from Desktop GroupChatChannelDialog.tsx:60. */
private val GROUP_TOPICS = listOf("Daily standup", "Research and findings", "Content and social", "Client delivery", "Engineering", "Ops and finance", "Planning")

/**
 * NEW GROUP (Desktop GroupChatChannelDialog.tsx): dot-word title, channel name, members with search, default responder,
 * topic with chips, working folder. The backend room record has no metadata field, so topic, default responder and
 * folder are kept on this device, keyed by the room id ([GroupRoomMeta]).
 */
@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
internal fun NewGroupChatSheet(store: BotModeStore, onDismiss: () -> Unit, onCreatedRoom: ((String) -> Unit)? = null, onCreated: (GroupRoom) -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val ctx = androidx.compose.ui.platform.LocalContext.current
    var name by remember { mutableStateOf("") }
    var memberQuery by remember { mutableStateOf("") }
    var topic by remember { mutableStateOf("") }
    var folder by remember { mutableStateOf("") }
    var responder by remember { mutableStateOf("") }
    var respOpen by remember { mutableStateOf(false) }
    val memberRows = remember { mutableMapOf<String, LayoutCoordinates>() }
    var pairTarget by remember { mutableStateOf<String?>(null) }
    var pairLimit by remember { mutableStateOf(false) }
    val selected = remember { mutableStateListOf<String>() }
    var vendors by remember { mutableStateOf<Map<String, String>>(emptyMap()) }
    var saving by remember { mutableStateOf(false) }
    var nameError by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(store.bots.size) { vendors = VendorGroupTurn.labels(store.bots.map { it.id }) }
    // Coding agents picked: the chat is a room. Bots join it by their session.
    val agents = remember { mutableStateListOf<AgentPick>() }
    LaunchedEffect(Unit) { if (onCreatedRoom != null) RoomsStore.refresh() }
    fun createRoom() {
        val picks = agents.toMutableList()
        store.bots.filter { it.id in selected }.forEach { b ->
            picks.add(RoomsStore.pick(b.id) ?: run { error = "${b.displayName} isn't running on your computer, so it can't join a chat with coding agents."; return })
        }
        saving = true
        scope.launch {
            when (val r = RoomsStore.create(name.trim(), picks)) {
                is RoomResult.Ok -> r.value.let { (id, problem) ->
                    if (problem != null) android.widget.Toast.makeText(ctx, problem, android.widget.Toast.LENGTH_LONG).show()
                    onCreatedRoom?.invoke(id)
                }
                is RoomResult.Failed -> error = r.message
            }
            saving = false
        }
    }
    fun create() {
        if (name.isBlank()) { nameError = true; return }
        if (agents.isNotEmpty()) { createRoom(); return }
        if (selected.size < 2) { error = "Pick at least two bots."; return }
        saving = true
        scope.launch {
            when (val r = store.createGroup(name.trim(), store.bots.filter { it.id in selected }, vendors.keys)) {
                is BotsResult.Ok -> {
                    GroupRoomMeta.save(ctx, r.value.id, topic.trim(), responder, folder.trim())
                    onCreated(r.value)
                }
                is BotsResult.Failed -> error = r.message
            }
            saving = false
        }
    }
    LibrarySheet(
        title = "", testTag = "newGroupSheet", onDismiss = onDismiss,
        leading = LibrarySheetAction("Cancel", enabled = !saving, onClick = onDismiss),
        trailing = LibrarySheetAction(if (saving) "Creating\u2026" else "Create group", enabled = !saving, bold = true, testTag = "newGroupCreate", onClick = ::create),
    ) {
        Column(Modifier.fillMaxWidth().heightIn(max = 620.dp).verticalScroll(rememberScrollState()).padding(vertical = 8.dp)) {
            Box(Modifier.padding(horizontal = 20.dp, vertical = 4.dp)) { com.allternit.core.design.BlockText("NEW GROUP") }
            Text("A channel where bots collaborate in bounded rounds.", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 4.dp))
            SectionHeader("Channel name")
            Box(Modifier.padding(horizontal = 16.dp)) { LibraryField("", name, "Launch crew", "newGroupName") { name = it; nameError = false } }
            if (nameError) Text("Channel name is required.", color = AllternitStatic.StatusError, fontSize = 12.5.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 4.dp).testTag("newGroupNameError"))
            SectionHeader("Members")
            Box(Modifier.padding(horizontal = 16.dp)) { LibraryField("", memberQuery, "Search bots", "newGroupMemberSearch") { memberQuery = it } }
            val mq = memberQuery.trim().lowercase()
            val shown = store.bots.filter { mq.isEmpty() || it.displayName.lowercase().contains(mq) }
            val visibleIds = shown.map { it.id }
            Text(
                if (pairLimit) "Choose up to six bots. Remove a member to add this pair."
                else "Tap members or hold one avatar and drag it onto another.",
                color = c.textSecondary, fontSize = 12.sp,
                modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp),
            )
            Gap(6.dp)
            RowGroup {
                shown.forEachIndexed { i, b ->
                    DisposableEffect(b.id) {
                        onDispose { memberRows.remove(b.id) }
                    }
                    val on = b.id in selected
                    Row(
                        Modifier.fillMaxWidth()
                            .onGloballyPositioned { memberRows[b.id] = it }
                            .background(if (pairTarget == b.id) c.fillNeutral else Color.Transparent)
                            .clickable(enabled = !saving) {
                                pairLimit = false
                                if (on) {
                                    selected.remove(b.id)
                                    if (responder == b.id) responder = ""
                                } else if (selected.size < 6) {
                                    selected.add(b.id)
                                }
                            }.testTag("newGroupMember${b.id}").padding(horizontal = 16.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        // Restrict long press to the avatar. Names stay scrollable and tappable.
                        var avatar by remember(b.id) { mutableStateOf<LayoutCoordinates?>(null) }
                        Box(Modifier.onGloballyPositioned { avatar = it }
                            .pointerInput(b.id, visibleIds, saving) {
                                if (saving) return@pointerInput
                                fun hit(point: Offset): String? = visibleIds.firstOrNull { id ->
                                    val row = memberRows[id]
                                    id != b.id && row != null && row.isAttached && row.boundsInRoot().contains(point)
                                }
                                var point = Offset.Unspecified
                                try {
                                    detectDragGesturesAfterLongPress(
                                        onDragStart = { point = Offset.Unspecified; pairLimit = false },
                                        onDragCancel = { pairTarget = null },
                                        onDragEnd = {
                                            val dest = if (point == Offset.Unspecified) null else hit(point)
                                            pairTarget = null
                                            if (dest != null) {
                                                val additions = listOf(b.id, dest).filterNot { it in selected }
                                                pairLimit = selected.size + additions.size > 6
                                                if (!pairLimit) selected.addAll(additions)
                                            }
                                        },
                                    ) { change, _ ->
                                        val origin = avatar
                                        point = if (origin != null && origin.isAttached) origin.localToRoot(change.position) else Offset.Unspecified
                                        pairTarget = if (point == Offset.Unspecified) null else hit(point)
                                        change.consume()
                                    }
                                } finally {
                                    pairTarget = null
                                }
                            }) { BotAvatar(b, 28.dp) }
                        Column(Modifier.weight(1f)) {
                            com.allternit.core.design.BotNameText(b.displayName, color = c.textPrimary, fontSize = 15.sp)
                            Text("@${BotModeStore.slugify(b.displayName)}", color = c.textSecondary, fontSize = 12.sp)
                        }
                        Box(Modifier.size(20.dp).border(BorderStroke(1.5.dp, if (on) c.accentPrimary else c.borderStrong), CircleShape), contentAlignment = Alignment.Center) {
                            if (on) Box(Modifier.size(10.dp).clip(CircleShape).background(c.accentPrimary))
                        }
                    }
                    if (i < shown.lastIndex) Hairline()
                }
            }
            Text(if (selected.size < 2 && agents.isEmpty()) "Pick at least two" else "${selected.size} selected", color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp).testTag("newGroupCount"))
            if (onCreatedRoom != null && RoomsStore.available) RoomAgentsSection(agents)
            // Today's group settings; a chat with coding agents has none of them.
            if (agents.isNotEmpty()) Text(RoomDefaults.WAKE_RULE, color = c.textSecondary, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 8.dp))
            else {
            SectionHeader("Default responder")
            Box(Modifier.padding(horizontal = 16.dp)) {
                val label = store.bots.firstOrNull { it.id == responder && it.id in selected }?.displayName ?: "First available"
                Row(
                    Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).clickable { respOpen = true }.testTag("newGroupResponder").padding(horizontal = 14.dp, vertical = 12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(label, color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f))
                    Icon(painterResource(com.allternit.core.design.R.drawable.ph_caret_down), null, tint = c.textTertiary, modifier = Modifier.size(12.dp))
                }
                androidx.compose.material3.DropdownMenu(expanded = respOpen, onDismissRequest = { respOpen = false }) {
                    androidx.compose.material3.DropdownMenuItem(text = { Text("First available") }, onClick = { responder = ""; respOpen = false })
                    store.bots.filter { it.id in selected }.forEach { b -> androidx.compose.material3.DropdownMenuItem(text = { Text(b.displayName) }, onClick = { responder = b.id; respOpen = false }) }
                }
            }
            SectionHeader("Topic")
            Box(Modifier.padding(horizontal = 16.dp)) { LibraryField("", topic, "What is this channel for?", "newGroupTopic") { topic = it } }
            androidx.compose.foundation.layout.FlowRow(Modifier.padding(horizontal = 16.dp, vertical = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                GROUP_TOPICS.forEach { t ->
                    val on = topic == t
                    Text(t, color = if (on) c.bgPrimary else c.textPrimary, fontSize = 13.sp, modifier = Modifier.clip(CircleShape).background(if (on) c.textPrimary else c.fillNeutral).clickable { topic = t }.testTag("newGroupTopic$t").padding(horizontal = 12.dp, vertical = 7.dp))
                }
            }
            SectionHeader("Working folder")
            Box(Modifier.padding(horizontal = 16.dp)) { LibraryField("", folder, "None chosen", "newGroupFolder") { folder = it } }
            }
            error?.let { ErrorLine(it) }
        }
    }
}

/** Topic, default responder and working folder of a room, per device (the bot-groups record has no field for them). */
internal object GroupRoomMeta {
    private const val PREFS = "allternit_bots"
    fun save(ctx: Context, roomId: String, topic: String, responderId: String, folder: String) {
        ctx.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
            .putString("group-meta-$roomId", buildJsonObject { put("topic", topic); put("default_responder_id", responderId); put("working_folder", folder) }.toString()).apply()
    }
}

/** Add bots to a room, up to six members (iOS AddGroupMembersSheet). */
@Composable
private fun AddGroupMembersSheet(room: GroupRoom, store: BotModeStore, onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val candidates = store.bots.filter { b -> room.members.none { it.botId == b.id } }
    val space = 6 - room.members.size
    val selected = remember { mutableStateListOf<String>() }
    var vendors by remember { mutableStateOf<Map<String, String>>(emptyMap()) }
    var saving by remember { mutableStateOf(false) }
    LaunchedEffect(candidates.size) { vendors = VendorGroupTurn.labels(candidates.map { it.id }) }
    fun add() {
        saving = true
        val added = candidates.filter { it.id in selected }.map { GroupMember(it.id, it.displayName, BotModeStore.slugify(it.displayName), if (vendors[it.id] != null) "vendor" else "native", null) }
        scope.launch {
            store.saveGroup(room.copy(members = room.members + added, updatedAt = GroupRoom.now()))
            saving = false
            onDismiss()
        }
    }
    LibrarySheet(
        title = "Add members", testTag = "addGroupMembersSheet", onDismiss = onDismiss,
        leading = LibrarySheetAction("Cancel", enabled = !saving, onClick = onDismiss),
        trailing = LibrarySheetAction(if (saving) "Adding…" else "Add", enabled = selected.isNotEmpty() && !saving, bold = true, testTag = "addGroupMembersAdd", onClick = ::add),
    ) {
        Column(Modifier.fillMaxWidth().heightIn(max = 560.dp).verticalScroll(rememberScrollState()).padding(vertical = 8.dp)) {
            when {
                candidates.isEmpty() -> Text("Every bot is already in this room.", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.padding(20.dp))
                space <= 0 -> Text("This room is full (6 members).", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.padding(20.dp))
                else -> {
                    RowGroup {
                        candidates.forEachIndexed { i, b ->
                            val on = b.id in selected
                            Row(
                                Modifier.fillMaxWidth().clickable { if (on) selected.remove(b.id) else if (selected.size < space) selected.add(b.id) }.testTag("addGroupMember${b.id}").padding(horizontal = 16.dp, vertical = 10.dp),
                                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
                            ) {
                                BotAvatar(b, 28.dp)
                                Column(Modifier.weight(1f)) {
                                    com.allternit.core.design.BotNameText(b.displayName, color = c.textPrimary, fontSize = 15.sp)
                                    vendors[b.id]?.let { Text("Runs on $it", color = c.textSecondary, fontSize = 12.sp) }
                                }
                                if (on) Text("✓", color = c.accentPrimary, fontSize = 16.sp, fontWeight = FontWeight.Bold)
                            }
                            if (i < candidates.lastIndex) Hairline()
                        }
                    }
                    Text("Up to $space more.", color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 6.dp))
                }
            }
        }
    }
}

/**
 * One room (iOS GroupChatView): it opens on the group stage (the members on a strip over the
 * room's brief), and a swipe up or a send flies them into the header's members pill; a tap on the
 * pill brings them back. `@name` targets members; `@everyone` asks all.
 */
@Composable
internal fun GroupRoomScreen(groupId: String, host: BotsHost, store: BotModeStore, nav: BotNavigator) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val speaking = GroupChatRounds.speaker(groupId)
    val running = GroupChatRounds.isRunning(groupId)
    var docked by remember(groupId) { mutableStateOf(false) }
    var adding by remember { mutableStateOf(false) }
    LaunchedEffect(groupId) { if (store.group(groupId) == null) store.refreshGroups() }
    val room = store.group(groupId)
    if (room == null) {
        BotScreen("Group", nav, testTag = "botGroupScreen") {
            Text("Group not found. This room was deleted on another device.", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.padding(20.dp))
        }
        return
    }
    // The room's own Look, in its members' colours.
    val publishLook = com.allternit.core.design.LocalLookChrome.current.publish
    val lookScreen = com.allternit.core.design.LookScreen(
        com.allternit.core.design.LookSurface.Group, "group:$groupId", room.members.map { store.bot(it.botId)?.accentHex },
    )
    DisposableEffect(lookScreen, publishLook) {
        val undo = publishLook(lookScreen)
        onDispose { undo() }
    }
    var prefill by remember { mutableStateOf<String?>(null) }
    var restore by remember { mutableStateOf<List<com.allternit.feature.chat.ChatAttachmentInput>?>(null) }
    fun send(raw: String, files: List<com.allternit.feature.chat.ChatAttachmentInput> = emptyList()) {
        val text = raw.trim()
        if (text.isEmpty() || running) return
        docked = true
        scope.launch {
            // Upload once for every member's turn. Words that did not go out are put back in the composer with their files.
            val refused = GroupChatRounds.say(store, host.backend, groupId, text) { BotAttachments.upload(host.backend, context.contentResolver, files) }
            if (refused != null) { prefill = text; restore = files }
        }
    }
    val count = room.members.size
    Column(Modifier.fillMaxSize().testTag("botGroupScreen")) {
        BotScreen("# ${room.name}", nav, testTag = "botGroupHeader", trailing = {
            Icon(painterResource(com.allternit.core.design.R.drawable.ph_plus), "Add members", tint = if (running) c.textTertiary else c.textPrimary, modifier = Modifier.size(40.dp).clip(CircleShape).clickable(enabled = !running) { adding = true }.padding(10.dp).testTag("groupAddMembers"))
        }) {
            Column(Modifier.fillMaxSize()) {
                // The members pill: N bots · you; docked, their faces, and a tap brings the stage back.
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.Center) {
                    Row(
                        Modifier.clip(CircleShape).border(BorderStroke(1.dp, c.borderSubtle), CircleShape).clickable(enabled = docked) { docked = false }
                            .semantics { contentDescription = if (docked) "Show the $count bots" else "$count bots and you" }.testTag("groupMembersPill").padding(horizontal = 10.dp, vertical = 4.dp),
                        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp),
                    ) {
                        if (docked) GroupFaces(store, room.members.map { it.botId }, 16.dp)
                        Text("$count ${if (count == 1) "bot" else "bots"} · you", color = c.textSecondary, fontSize = 12.sp)
                    }
                }
                androidx.compose.animation.AnimatedVisibility(
                    visible = !docked,
                    enter = scaleIn(tween(440, easing = CubicBezierEasing(0.65f, 0f, 0.35f, 1f)), initialScale = 0.2f, transformOrigin = androidx.compose.ui.graphics.TransformOrigin(0.5f, 0f)) + fadeIn(tween(440)),
                    exit = scaleOut(tween(440, easing = CubicBezierEasing(0.65f, 0f, 0.35f, 1f)), targetScale = 0.15f, transformOrigin = androidx.compose.ui.graphics.TransformOrigin(0.5f, 0f)) + fadeOut(tween(440)),
                ) {
                    GroupStage(room, store, speaking, onSuggestion = { send(it) }, onDock = { docked = true })
                }
                Box(Modifier.weight(1f)) {
                    GroupLog(room, store, speaking, GroupChatRounds.problem(groupId), docked, Modifier.fillMaxSize())
                    if (count > 1) GroupScrubRail(store, room.members, Modifier.align(Alignment.CenterEnd))
                }
                host.composer(
                    BotComposerSpec(
                        sessionOpen = true, onNewThread = { nav.reset() },
                        placeholder = "Message #${room.name} · @ a bot to start a thread",
                        isStreaming = running,
                        prefill = prefill, onPrefillConsumed = { prefill = null },
                        restoreAttachments = restore, onAttachmentsRestored = { restore = null },
                        onSend = { req -> send(req.text, req.attachments) },
                        onStop = { GroupChatRounds.stop(groupId) },
                    ),
                )
            }
        }
    }
    if (adding) AddGroupMembersSheet(room, store) { adding = false }
}

@Composable
private fun GroupLog(room: GroupRoom, store: BotModeStore, speaking: String?, runError: String?, docked: Boolean, modifier: Modifier) {
    val c = AllternitTheme.colors
    val list = rememberLazyListState()
    val view = LocalView.current
    val scope = rememberCoroutineScope()
    // Follow the log only while the reader is at the bottom; only their own drag releases it.
    var tail by remember { mutableStateOf(TailFollow()) }
    val tailConnection = remember {
        object : NestedScrollConnection {
            override fun onPreScroll(available: Offset, source: NestedScrollSource): Offset {
                // Only a list that can move back releases: a drag at the top of a short thread must not.
                if (source == NestedScrollSource.UserInput && available.y > 0f && list.canScrollBackward) tail = tail.userScrolledUp()
                return Offset.Zero
            }
        }
    }
    LaunchedEffect(list) {
        snapshotFlow { !list.canScrollForward }.collect { atBottom -> if (atBottom) tail = tail.reachedBottom() }
    }
    LaunchedEffect(room.log.lastOrNull()?.id) { if (room.log.lastOrNull()?.from == "user") tail = tail.sent() }
    LaunchedEffect(room.log.size, speaking) {
        val n = room.log.size + (if (speaking != null) 1 else 0)
        if (n <= 0) return@LaunchedEffect
        if (!tail.follows) { tail = tail.grew(); return@LaunchedEffect }
        list.animateScrollToItem(n - 1)
        list.scrollBy(100_000f)
    }
    Box(modifier) {
    LazyColumn(Modifier.fillMaxSize().nestedScroll(tailConnection).testTag("groupLog"), state = list, contentPadding = androidx.compose.foundation.layout.PaddingValues(horizontal = 14.dp, vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        if (room.log.isEmpty() && docked) item { Text("Say hi. Everyone answers, or @mention one of them.", color = c.textSecondary, fontSize = 14.sp) }
        items(room.log, key = { it.id }) { m -> GroupMessageRow(m, store) }
        if (speaking != null) item {
            val bot = store.bot(speaking)
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                MemberFace(store, speaking, 22.dp, live = true)
                Text("${bot?.displayName ?: room.members.firstOrNull { it.botId == speaking }?.displayName ?: "A bot"} is typing…", color = c.textSecondary, fontSize = 13.sp)
            }
        }
        if (runError != null) item { Text(runError, color = AllternitStatic.StatusError, fontSize = 12.sp) }
    }
    if (tail.hasNew) {
        Row(
            Modifier.align(Alignment.BottomCenter).padding(bottom = 12.dp)
                .height(40.dp)
                .shadow(4.dp, CircleShape)
                .clip(CircleShape)
                .background(c.bgPanel)
                .border(1.dp, c.borderSubtle, CircleShape)
                .testTag("groupJumpToBottom")
                .clickable(role = Role.Button) {
                    Haptics.perform(view, Haptics.Kind.Tap)
                    scope.launch {
                        val count = list.layoutInfo.totalItemsCount
                        if (count > 0) {
                            list.scrollToItem(count - 1)
                            list.scrollBy(100_000f)
                        }
                        tail = tail.jumped()
                    }
                }
                .semantics { contentDescription = "New text below, jump to latest" }
                .padding(horizontal = 14.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text("New text", color = c.textPrimary, fontSize = 13.sp)
            Icon(painterResource(com.allternit.core.design.R.drawable.ph_arrow_down), null, tint = c.textPrimary, modifier = Modifier.size(15.dp))
        }
    }
    }
}

/** A user bubble on the right, a bot line with its face on the left (iOS GroupMessageRow). */
@Composable
private fun GroupMessageRow(m: GroupMessage, store: BotModeStore) {
    val c = AllternitTheme.colors
    if (m.from == "user") {
        Row(Modifier.fillMaxWidth()) {
            Spacer(Modifier.weight(1f).widthIn(min = 40.dp))
            Text(m.text, color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.clip(RoundedCornerShape(16.dp)).background(c.accentPrimary.copy(alpha = 0.14f)).padding(horizontal = 12.dp, vertical = 8.dp))
        }
    } else {
        Row(Modifier.fillMaxWidth().padding(end = 20.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            MemberFace(store, m.botId ?: "bot", 28.dp)
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                com.allternit.core.design.BotNameText(m.displayName ?: "Bot", color = c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
                SelectionContainer { Text(m.text, color = c.textPrimary, fontSize = 15.sp) }
            }
        }
    }
}

/**
 * The group stage, phone layout (iOS GroupStageView): the cast on one strip (the one talking
 * lifted), then the room's brief with two suggestions to send. A swipe up docks it.
 */
@Composable
private fun GroupStage(room: GroupRoom, store: BotModeStore, speaking: String?, onSuggestion: (String) -> Unit, onDock: () -> Unit) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val reduceMotion = remember { android.provider.Settings.Global.getFloat(context.contentResolver, android.provider.Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f }
    val float by rememberInfiniteTransition(label = "groupFloat").animateFloat(0f, 1f, infiniteRepeatable(tween(1400), RepeatMode.Reverse), label = "groupFloatY")
    val width = LocalConfiguration.current.screenWidthDp
    val face = minOf(48f, (width - 28f) / maxOf(1, room.members.size) - 8f).dp
    fun color(i: Int, botId: String) = hexColor(store.bot(botId)?.accentHex ?: GROUP_PALETTE[i % GROUP_PALETTE.size])
    var drag by remember { mutableStateOf(0f) }
    Column(
        Modifier.fillMaxWidth()
            .background(Brush.radialGradient(listOf(color(0, room.members.firstOrNull()?.botId.orEmpty()).copy(alpha = 0.16f), Color.Transparent)))
            .pointerInput(Unit) {
                detectVerticalDragGestures(onDragStart = { drag = 0f }, onDragEnd = { if (drag < -40f * density) onDock() }) { _, d -> drag += d }
            }
            .testTag("groupStage").padding(start = 14.dp, end = 14.dp, top = 8.dp, bottom = 6.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Row(Modifier.fillMaxWidth().padding(top = 6.dp), verticalAlignment = Alignment.Bottom) {
            room.members.forEachIndexed { i, m ->
                val talking = m.botId == speaking
                val lift = if (reduceMotion) 0f else if (talking) -4f - 8f * float else -3f * float
                Column(Modifier.weight(1f), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Box(Modifier.offset(y = lift.dp)) { MemberFace(store, m.botId, face, live = talking) }
                    Box(Modifier.width(face * 0.5f).heightIn(min = 3.dp, max = 3.dp).clip(CircleShape).background(color(i, m.botId).copy(alpha = 0.35f)))
                    com.allternit.core.design.BotNameText(m.displayName, color = if (talking) c.textPrimary else c.textSecondary, fontSize = 11.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
        }
        Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.bgPanel).border(BorderStroke(1.dp, c.borderSubtle), RoundedCornerShape(14.dp)).padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text("# ${room.name}", color = c.textTertiary, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
            val talkingName = speaking?.let { id -> room.members.firstOrNull { it.botId == id }?.displayName }
            val last = room.log.lastOrNull { it.from != "user" && it.text.isNotBlank() }
            when {
                talkingName != null -> Text("$talkingName is speaking…", color = c.textPrimary, fontSize = 14.sp)
                last != null -> Text(buildAnnotatedString {
                    withStyle(SpanStyle(fontWeight = FontWeight.SemiBold)) { append(last.displayName ?: "A bot") }
                    append(": “${last.text.lines().joinToString(" ").take(140)}”")
                }, color = c.textPrimary, fontSize = 14.sp, maxLines = 3, overflow = TextOverflow.Ellipsis)
                else -> Text("Everyone answers, or @mention one of them.", color = c.textSecondary, fontSize = 14.sp)
            }
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                (if (room.log.isEmpty()) listOf("Introduce yourselves", "What can this room do?") else listOf("Catch me up", "What's next?")).forEach { s ->
                    Pill(s, "groupSuggestion${s.take(8)}", enabled = speaking == null) { onSuggestion(s) }
                }
            }
        }
    }
}
