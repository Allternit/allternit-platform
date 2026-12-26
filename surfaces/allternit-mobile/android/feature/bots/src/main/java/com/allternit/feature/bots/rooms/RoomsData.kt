package com.allternit.feature.bots.rooms

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.allternit.core.api.ApiCall
import com.allternit.core.api.ApiResult
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.auth.AuthState
import com.allternit.feature.artifacts.LibraryNet
import com.allternit.feature.artifacts.bool
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.friendly
import com.allternit.feature.artifacts.list
import com.allternit.feature.artifacts.long
import com.allternit.feature.artifacts.obj
import com.allternit.feature.artifacts.str
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.put

// Wire shapes of contracts/agent-rooms (v1); only the fields Android reads.

/** Defaults Eoj has not decided yet (contract README). The cloud enforces them; these only word the screens. */
internal object RoomDefaults {
    const val KEPT_DAYS = 7
    const val HISTORY_DAYS = 30
    const val WAKE_RULE = "Your posts wake everyone. An agent's post wakes only the agents it names."
}

internal data class RoomSummary(val id: String, val name: String, val ownerId: String, val status: String, val paused: Boolean, val unread: Int, val memberCount: Int, val updatedAt: String)

internal data class RoomPerson(val userId: String, val display: String, val role: String, val status: String)

internal data class RoomMember(
    val id: String, val ownerId: String, val address: String, val runtimeId: String, val display: String,
    val online: Boolean, val needsUpdate: Boolean, val botId: String?, val note: String?,
)

internal data class RoomDetail(val id: String, val name: String, val ownerId: String, val paused: Boolean, val people: List<RoomPerson>, val members: List<RoomMember>) {
    /** Computers on, out of the computers in the room. */
    val computersOn get() = members.filter { it.online }.map { it.runtimeId }.distinct().size
    val computers get() = members.map { it.runtimeId }.distinct().size
}

internal data class TraceStep(val state: String, val stage: String, val at: String, val note: String?)

internal data class Receipt(val memberId: String, val state: String, val stage: String, val note: String, val at: String, val trace: List<TraceStep>) {
    /** Only the cloud has this copy, so it can still be cancelled. */
    val keptInCloud get() = state == "queued" && stage == "cloud"
}

private fun millis(iso: String): Long? = runCatching { java.time.OffsetDateTime.parse(iso).toInstant().toEpochMilli() }.getOrNull()

internal data class RoomPost(
    val id: String, val seq: Long, val authorKind: String, val authorUserId: String, val authorDisplay: String, val authorMemberId: String?,
    val text: String, val mentions: List<String>, val replyTo: String?, val createdAt: String, val receipts: List<Receipt>,
)

/**
 * Where a poll reads from, so every post that can still change is read again: the last 30, and back to
 * the oldest unfinished receipt within 100 (web: `readFrom` in lib/agent-rooms/store.ts).
 */
internal fun readFrom(posts: List<RoomPost>): Long {
    val recent = posts.takeLast(30).firstOrNull()?.seq ?: return 0
    val open = posts.takeLast(100).firstOrNull { p -> p.receipts.any { it.state == "queued" || it.state == "pushed" } }?.seq
    return minOf(open ?: recent, recent) - 1
}

internal data class RosterSession(val address: String, val harness: String, val botId: String?, val status: String?, val repo: String?, val branch: String?) {
    val shortName get() = address.substringAfter('/')
}

internal data class RosterMachine(val userId: String, val person: String, val me: Boolean, val runtimeId: String, val name: String, val online: Boolean, val sessions: List<RosterSession>)

/** One pickable agent: a session on a computer. */
internal data class AgentPick(val address: String, val runtimeId: String)

internal data class DirectResult(val state: String, val stage: String?, val note: String, val messageId: String?)

/** A message to one agent. The server lists it without its text. */
internal data class SentMessage(val id: String, val to: String, val state: String, val stage: String?, val note: String, val createdAt: String) {
    /** Only the cloud has it, so it can still be cancelled. */
    val kept get() = state == "queued" && stage == "cloud"

    /** How it ended, or where it is, in plain words. */
    val title get() = when (state) {
        "queued" -> if (kept) "Waiting to be delivered" else "On their computer"
        "pushed" -> "Sent, not confirmed"
        "delivered" -> "Delivered"
        "read" -> "Read"
        "held" -> "Waiting for approval"
        "refused" -> "Refused, so not delivered"
        "expired" -> "Expired, so not delivered"
        "cancelled" -> "Cancelled, so not delivered"
        else -> "Not delivered"
    }
}

internal sealed interface RoomResult<out T> {
    data class Ok<T>(val value: T) : RoomResult<T>
    data class Failed(val message: String, val status: Int? = null) : RoomResult<Nothing>
}

/** The cloud room and team routes, with today's bearer. Never routed through a computer. */
internal object RoomsApi {
    private suspend fun call(method: String, path: List<String>, body: JsonElement? = null, after: Long? = null, doing: String): RoomResult<JsonObject> {
        val url = LibraryNet.config.cloudBaseUrl.newBuilder().addPathSegments("api/v1")
            .apply { path.forEach { addPathSegment(it) }; if (after != null) addQueryParameter("after", after.toString()) }.build()
        val request = ApiCall.request(method, url, body?.toString() ?: if (method == "GET" || method == "DELETE") null else "{}")
        return when (val r = ApiCall.executeJson(LibraryNet.okHttp, request)) {
            is ApiResult.Ok -> RoomResult.Ok(r.value.obj ?: JsonObject(emptyMap()))
            is ApiResult.HttpError -> RoomResult.Failed(r.message ?: r.friendly(doing), r.status)
            else -> RoomResult.Failed(r.friendly(doing))
        }
    }

    private fun <T> RoomResult<JsonObject>.map(f: (JsonObject) -> T?): RoomResult<T> = when (this) {
        is RoomResult.Ok -> f(value)?.let { RoomResult.Ok(it) } ?: RoomResult.Failed("This app needs an update to read that.")
        is RoomResult.Failed -> this
    }

    private fun strings(o: JsonObject, key: String) = (o[key] as? JsonArray)?.mapNotNull { (it as? JsonPrimitive)?.contentOrNull }.orEmpty()

    private fun paused(o: JsonObject) = o["paused"] is JsonObject

    private fun summary(o: JsonObject): RoomSummary? = o.str("roomId")?.let {
        RoomSummary(it, o.str("name").orEmpty(), o.str("ownerId").orEmpty(), o.str("status") ?: "joined", paused(o), (o.long("unread") ?: 0).toInt(), (o.long("memberCount") ?: 0).toInt(), o.str("updatedAt").orEmpty())
    }

    private fun member(o: JsonObject): RoomMember? = o.str("memberId")?.let {
        RoomMember(it, o.str("ownerId").orEmpty(), o.str("address").orEmpty(), o.str("runtimeId").orEmpty(), o.str("display") ?: "Agent", o.bool("online") ?: false, o.bool("needsUpdate") ?: false, o.str("botId"), o.str("note"))
    }

    private fun detail(o: JsonObject): RoomDetail? = o.str("roomId")?.let { id ->
        RoomDetail(
            id, o.str("name").orEmpty(), o.str("ownerId").orEmpty(), paused(o),
            o.list("people").mapNotNull { p -> p.str("userId")?.let { RoomPerson(it, p.str("display") ?: "Teammate", p.str("role").orEmpty(), p.str("status").orEmpty()) } },
            o.list("members").mapNotNull { member(it) },
        )
    }

    private fun receipt(o: JsonObject): Receipt? = o.str("memberId")?.let {
        Receipt(
            it, o.str("state").orEmpty(), o.str("stage").orEmpty(), o.str("note").orEmpty(), o.str("at").orEmpty(),
            o.list("trace").map { t -> TraceStep(t.str("state").orEmpty(), t.str("stage").orEmpty(), t.str("at").orEmpty(), t.str("note")) },
        )
    }

    private fun post(o: JsonObject, receipts: List<JsonObject> = o.list("receipts")): RoomPost? {
        val id = o.str("postId") ?: return null
        val a = o.child("author") ?: return null
        return RoomPost(
            id, o.long("seq") ?: 0, a.str("kind") ?: "agent", a.str("userId").orEmpty(), a.str("display") ?: "Member", a.str("memberId"),
            o.str("text").orEmpty(), strings(o, "mentions"), o.str("replyTo"), o.str("createdAt").orEmpty(), receipts.mapNotNull { receipt(it) },
        )
    }

    private const val ROOMS = "agent-rooms"

    suspend fun list(): RoomResult<List<RoomSummary>> = call("GET", listOf(ROOMS), doing = "load your chats").map { o -> o.list("rooms").mapNotNull { summary(it) } }
    suspend fun room(id: String): RoomResult<RoomDetail> = call("GET", listOf(ROOMS, id), doing = "load the chat").map { detail(it) }
    suspend fun create(name: String): RoomResult<RoomDetail> = call("POST", listOf(ROOMS), buildJsonObject { put("name", name) }, doing = "create the chat").map { detail(it) }
    suspend fun delete(id: String) = call("DELETE", listOf(ROOMS, id), doing = "delete the chat")
    suspend fun accept(id: String) = call("POST", listOf(ROOMS, id, "accept"), doing = "join the chat")
    suspend fun resume(id: String): RoomResult<RoomDetail> = call("POST", listOf(ROOMS, id, "resume"), doing = "resume the chat").map { detail(it) }
    suspend fun addMember(id: String, p: AgentPick) =
        call("POST", listOf(ROOMS, id, "members"), buildJsonObject { put("address", p.address); put("runtimeId", p.runtimeId) }, doing = "add the agent")
    suspend fun removeMember(id: String, memberId: String) = call("DELETE", listOf(ROOMS, id, "members", memberId), doing = "remove the agent")
    suspend fun invite(id: String, userId: String) = call("POST", listOf(ROOMS, id, "people"), buildJsonObject { put("userId", userId) }, doing = "invite them")
    suspend fun removePerson(id: String, userId: String) = call("DELETE", listOf(ROOMS, id, "people", userId), doing = "remove them")

    data class Page(val posts: List<RoomPost>, val nextAfter: Long, val olderCount: Int)

    suspend fun posts(id: String, after: Long): RoomResult<Page> = call("GET", listOf(ROOMS, id, "posts"), after = after, doing = "load posts")
        .map { o -> Page(o.list("posts").mapNotNull { post(it) }, o.long("nextAfter") ?: 0, (o.long("olderCount") ?: 0).toInt()) }

    suspend fun send(id: String, text: String, mentions: List<String>, key: String): RoomResult<RoomPost> {
        val body = buildJsonObject {
            put("text", text); put("mentions", JsonArray(mentions.map { JsonPrimitive(it) })); put("idempotencyKey", key)
        }
        return call("POST", listOf(ROOMS, id, "posts"), body, doing = "post").map { o -> o.child("post")?.let { post(it, o.list("receipts")) } }
    }

    /** Ends one member's kept copy (403 not yours to cancel, 404 gone, 409 being delivered or final). */
    suspend fun cancelCopy(id: String, postId: String, memberId: String): RoomResult<Receipt> =
        call("DELETE", listOf(ROOMS, id, "posts", postId, "receipts", memberId), doing = "cancel this copy").map { receipt(it) }

    // Team: the agents that can be picked, and "message only them".
    suspend fun roster(): RoomResult<List<RosterMachine>> = call("GET", listOf("team", "roster"), doing = "load your team").map { o ->
        o.list("people").flatMap { p ->
            p.list("machines").map { m ->
                RosterMachine(
                    p.str("userId").orEmpty(), p.str("display") ?: "Teammate", p.bool("me") ?: false,
                    m.str("runtimeId").orEmpty(), m.str("name") ?: "Computer", m.bool("online") ?: false,
                    (m.list("sessions") + m.list("bots")).mapNotNull { s ->
                        s.str("address")?.let { RosterSession(it, s.str("harness").orEmpty(), s.str("botId"), s.str("status"), s.str("repo"), s.str("branch")) }
                    },
                )
            }
        }
    }

    /** To that member only, on that member's computer: the address may be on two. */
    suspend fun direct(to: RoomMember, message: String, key: String): RoomResult<DirectResult> =
        call(
            "POST", listOf("team", "send"),
            buildJsonObject { put("to", to.address); put("toRuntimeId", to.runtimeId); put("message", message); put("idempotencyKey", key) }, doing = "send the message",
        ).map { o -> DirectResult(o.str("state") ?: "failed", o.str("stage"), o.str("note").orEmpty(), o.str("messageId")) }

    private fun sentMessage(o: JsonObject): SentMessage? = o.str("messageId")?.let {
        SentMessage(it, o.str("to").orEmpty(), o.str("state").orEmpty(), o.str("stage"), o.str("note").orEmpty(), o.str("createdAt").orEmpty())
    }

    suspend fun sentMessages(): RoomResult<List<SentMessage>> =
        call("GET", listOf("team", "messages"), doing = "load the messages you sent").map { o -> o.list("messages").mapNotNull { sentMessage(it) } }

    suspend fun cancelMessage(messageId: String): RoomResult<SentMessage> =
        call("DELETE", listOf("team", "messages", messageId), doing = "cancel the message").map { sentMessage(it) }
}

/** The rooms shown in Group chats. [available] turns on only after the server answers; a 404 leaves the app as it was. */
internal object RoomsStore {
    var available by mutableStateOf(false)
        private set
    var rooms by mutableStateOf<List<RoomSummary>>(emptyList())
        private set
    val details = mutableStateMapOf<String, RoomDetail>()
    var roster by mutableStateOf<List<RosterMachine>>(emptyList())
        private set
    /** Copies with a cancel on the way. */
    private val cancelling = mutableStateMapOf<String, Boolean>()
    /** Receipts learned from a cancel, ahead of the next poll (a poll reads only recent and unfinished posts). */
    private val learned = mutableStateMapOf<String, Receipt>()
    /** Messages this person sent to one agent, oldest first. The server lists them. */
    private var messages by mutableStateOf<List<SentMessage>>(emptyList())
    /** What was typed for them, by message id: the server never returns it. */
    private val texts = mutableStateMapOf<String, String>()

    private var account: String? = null

    val me: String? get() = (AllternitAuth.state.value as? AuthState.SignedIn)?.account?.userId

    private fun checkAccount() {
        if (account == me) return
        account = me
        available = false
        rooms = emptyList()
        details.clear()
        roster = emptyList()
        cancelling.clear()
        learned.clear()
        messages = emptyList()
        texts.clear()
    }

    suspend fun refresh() {
        checkAccount()
        val started = account
        when (val r = RoomsApi.list()) {
            is RoomResult.Ok -> {
                if (started != me) return
                available = true
                rooms = r.value.sortedByDescending { it.updatedAt }
                // The list has no computers: "2 of 3 on" comes from each room.
                r.value.filter { it.status == "joined" }.forEach { refreshRoom(it.id) }
                refreshRoster()
            }
            is RoomResult.Failed -> if (r.status == 404) { available = false; rooms = emptyList() }
        }
    }

    suspend fun refreshRoom(id: String): RoomResult<RoomDetail> = RoomsApi.room(id).also { if (it is RoomResult.Ok) details[id] = it.value }

    suspend fun refreshRoster() {
        (RoomsApi.roster() as? RoomResult.Ok)?.let { roster = it.value }
    }

    fun session(m: RoomMember): RosterSession? = roster.firstOrNull { it.runtimeId == m.runtimeId }?.sessions?.firstOrNull { it.address == m.address }

    fun computerName(runtimeId: String): String? = roster.firstOrNull { it.runtimeId == runtimeId }?.name

    /** The pick for an app bot: my session that reports its botId. */
    fun pick(botId: String): AgentPick? = roster.filter { it.me }.firstNotNullOfOrNull { m ->
        m.sessions.firstOrNull { it.botId == botId }?.let { AgentPick(it.address, m.runtimeId) }
    }

    /** Creates the room and adds everyone picked. A member that can't be added is reported; the room stays. */
    suspend fun create(name: String, picks: List<AgentPick>): RoomResult<Pair<String, String?>> {
        val room = when (val r = RoomsApi.create(name.take(80))) {
            is RoomResult.Ok -> r.value
            is RoomResult.Failed -> return r
        }
        var problem: String? = null
        picks.forEach { p -> (RoomsApi.addMember(room.id, p) as? RoomResult.Failed)?.let { problem = "Couldn't add ${p.address}. ${it.message}" } }
        refresh()
        return RoomResult.Ok(room.id to problem)
    }

    fun copyKey(postId: String, memberId: String) = "$postId|$memberId"

    fun isCancelling(postId: String, memberId: String) = cancelling.containsKey(copyKey(postId, memberId))

    /** The polled receipt, unless a cancel already told us something at least as new about a kept copy. */
    fun current(postId: String, r: Receipt): Receipt {
        val newer = learned[copyKey(postId, r.memberId)] ?: return r
        val then = millis(r.at) ?: return r
        val now = millis(newer.at) ?: return r
        return if (r.keptInCloud && now >= then) newer else r
    }

    /** Cancels one member's kept copy. Returns what to say when it didn't happen. */
    suspend fun cancelCopy(roomId: String, post: RoomPost, memberId: String): String? {
        val key = copyKey(post.id, memberId)
        if (cancelling.containsKey(key)) return null
        cancelling[key] = true
        try {
            return when (val r = RoomsApi.cancelCopy(roomId, post.id, memberId)) {
                is RoomResult.Ok -> {
                    learned[key] = r.value
                    null
                }
                is RoomResult.Failed -> if (r.status == 409) {
                    val page = RoomsApi.posts(roomId, post.seq - 1) as? RoomResult.Ok
                    page?.value?.posts?.firstOrNull { it.id == post.id }?.receipts?.firstOrNull { it.memberId == memberId }
                        ?.let { learned[key] = it }
                    "It was already being delivered, so it can't be cancelled."
                } else r.message
            }
        } finally {
            cancelling.remove(key)
        }
    }

    /**
     * This person's messages to one member. The server names only the address, so the same address on
     * two computers shows both.
     */
    fun messagesTo(m: RoomMember): List<SentMessage> = messages.filter { it.to.equals(m.address, ignoreCase = true) }

    fun textOf(messageId: String): String? = texts[messageId]

    /** Returns what to say when the list couldn't be read. */
    suspend fun refreshMessages(): String? {
        checkAccount()
        val started = account
        return when (val r = RoomsApi.sentMessages()) {
            is RoomResult.Ok -> {
                if (started == me) {
                    // Sent from here but not listed: newer than this answer, or past the server's limit.
                    val known = r.value.map { it.id }.toSet()
                    messages = (r.value + messages.filter { it.id in texts && it.id !in known }).sortedBy { it.createdAt }
                }
                null
            }
            is RoomResult.Failed -> r.message
        }
    }

    /** Sends to that member only. Returns why it didn't go. */
    suspend fun sendMessage(text: String, to: RoomMember): String? {
        val started = account
        return when (val r = RoomsApi.direct(to, text, java.util.UUID.randomUUID().toString())) {
            is RoomResult.Ok -> {
                val out = r.value
                if (started != me) return null
                if (out.state == "failed" || out.state == "refused") return out.note
                val id = out.messageId ?: java.util.UUID.randomUUID().toString()
                texts[id] = text
                messages = messages.filter { it.id != id } + SentMessage(id, to.address, out.state, out.stage, out.note, java.time.Instant.now().toString())
                null
            }
            is RoomResult.Failed -> r.message
        }
    }

    /** Cancels a message only the cloud has. Returns what to say when it didn't happen. */
    suspend fun cancelMessage(id: String): String? = when (val r = RoomsApi.cancelMessage(id)) {
        is RoomResult.Ok -> {
            messages = messages.map { if (it.id == id) r.value else it }
            null
        }
        is RoomResult.Failed -> {
            if (r.status == 409) refreshMessages()
            r.message
        }
    }

    /** Delete for the owner, leave for anyone else. */
    suspend fun remove(room: RoomSummary): String? {
        val r = if (room.ownerId == me) RoomsApi.delete(room.id) else RoomsApi.removePerson(room.id, me ?: return null)
        if (r is RoomResult.Failed) return r.message
        rooms = rooms.filter { it.id != room.id }
        details.remove(room.id)
        return null
    }
}
