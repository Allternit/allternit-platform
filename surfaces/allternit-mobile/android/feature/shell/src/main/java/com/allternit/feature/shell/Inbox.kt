package com.allternit.feature.shell

import com.allternit.feature.bots.SendReview
import com.allternit.feature.bots.SendReviewBody
import com.allternit.feature.chat.AnswerCardHooks
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.gestures.AnchoredDraggableDefaults
import androidx.compose.foundation.gestures.AnchoredDraggableState
import androidx.compose.foundation.gestures.DraggableAnchors
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.anchoredDraggable
import androidx.compose.foundation.gestures.animateTo
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalContext
import kotlinx.coroutines.delay
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.IntOffset
import com.allternit.core.design.Motion
import kotlin.math.roundToInt
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.FriendlyErrorMessage
import com.allternit.core.design.FriendlyState
import com.allternit.core.design.FriendlyStyle
import com.allternit.core.design.Haptics
import com.allternit.core.design.rememberDockOffset
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.core.design.R as DesignR
import com.allternit.feature.chat.ChatBackend
import com.allternit.feature.chat.RuntimeCall
import com.allternit.feature.chat.SendProblem
import com.allternit.feature.chat.personProof
import com.allternit.feature.chat.sendProblem
import com.allternit.feature.chat.waitingItem
import java.net.URLEncoder
import java.time.OffsetDateTime
import com.allternit.core.api.launchDeleteBound as launch
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.put

// MARK: - Model (iOS Core/API/InboxClient.swift)

/** One "Needs you" item: runtime `GET /api/v1/inbox?scope=needs_you` → `{ needsYou: [...] }` (camelCase). */
internal data class InboxItem(
    val id: String,
    val kind: String,
    val botId: String,
    val botName: String,
    /** The bot thread behind a `reply` card. */
    val threadId: String? = null,
    val person: String?,
    val summary: String,
    val at: String,
    /** approve · open · reply · callback · retry */
    val primaryAction: String,
    val primaryLabel: String,
    val actions: List<String>,
    val severity: String?,
    val attentionKind: String?,
    val trust: String?,
    val sourceKind: String?,
    val text: String?,
    val contentHash: String?,
    val subkind: String?,
    val phone: PhoneHold?,
    /** Ready for you (CONTRACT.md section 7): drafted ahead by the ready scan. */
    val ready: Boolean = false,
    val readySeq: Int? = null,
    /** Ready v2: how the sequence answers this item (approve, reply, resolve, open). Null on a v1 answer. */
    val readyAnswer: String? = null,
    /** A kernel approval behind the row (`readyAnswer == "resolve"`). */
    val kernel: ReadyKernel? = null,
    /** The answer card (envelope v1 with `actions`); an unreadable one is null, never a lost row. */
    val card: JsonObject? = null,
    /** true = a row, card or notification may offer Approve. Missing means no (docs/contracts/CONTRACT-need-you.md section 1); read [approvesInline]. */
    val approveInline: Boolean? = null,
    /** The item's whole text, as the owner approves it (`full.text`). */
    val fullText: String? = null,
    /** The `review` key of a text, call or email. Null: the item has no such key. */
    val review: SendReview? = null,
    /** A held text (`subkind` text_send): the exact recipient, text and deadline (`detail.textSend`). */
    val textSend: TextSend? = null,
    /** The hash the review screen sends back with Send, so an edit after review answers 409 `changed`. */
    val payloadHash: String? = null,
    val expiresAt: String? = null,
    /** An outside app asking for Messages (`messages_access`, `detail.messagesAccess`). */
    val messagesAccess: MessagesAccess? = null,
    /** A held Mac calendar/reminders write (`subkind` device_write, `detail.deviceWrite`): method and every param. */
    val deviceWrite: DeviceWrite? = null,
) {
    /** In the Ready sequence and at the top of the Inbox. */
    val isReady: Boolean get() = kind == "ready_action" || ready
    val canApprove: Boolean get() = "approve" in actions
    /** The card kind: the server's `readyAnswer`; a v1 item is a ready_action, so it approves. An unknown word opens. */
    val answerKind: ReadyAnswerKind get() = when (readyAnswer) {
        "approve" -> ReadyAnswerKind.Approve
        "reply" -> ReadyAnswerKind.Reply
        "resolve" -> ReadyAnswerKind.Resolve
        "open" -> ReadyAnswerKind.Open
        null -> if (kind == "ready_action") ReadyAnswerKind.Approve else ReadyAnswerKind.Open
        else -> ReadyAnswerKind.Open
    }
    /** An approval row (not a phone hold, not another agent's held send): the Team map shows who approves it. */
    val isApprovalKind: Boolean get() = !isPhoneAction && !isPeerHeld && (kind == "approval" || canApprove)
    val canRetry: Boolean get() = "retry" in actions
    val isPeerHeld: Boolean get() = attentionKind == "peer_held"
    val isCritical: Boolean get() = kind == "attention" && severity == "critical"
    /** A held text to a person or group: Review only, approved only on the full review sheet. */
    val isTextSend: Boolean get() = subkind == "text_send"
    /** "Grant messages access": an outside app asks to read your iPhone Messages. Only the iPhone allows it (D4). */
    val isMessagesAccess: Boolean get() = subkind == "messages_access" || kind == "messages_access"
    /** A phone approval hold (a task step, a held text, a messages-access ask): Review only, never approved from the row. */
    val isPhoneAction: Boolean get() = subkind == "phone_action" || isTextSend || isMessagesAccess || isDeviceWrite
    /** A held write to the Mac's calendar or reminders (contract device-mac, section 8). */
    val isDeviceWrite: Boolean get() = subkind == "device_write"
    /** An agent's mail from your own account (`mail:<id>`). Its text is not in the item and this app has no screen for it: denied here, approved on the web or computer. */
    val isMailSend: Boolean get() = subkind == "mail_send"
    /** An email with no `review` key comes from an older computer that keeps only a preview. */
    private val isEmailWithoutReview: Boolean get() = kind == "email_draft" && review == null
    /** There is nothing whole to read, so Deny is the only answer. */
    val isDenyOnly: Boolean get() = if (isMailSend) false else if (review != null) !review.canApprove else isEmailWithoutReview || ("deny" in actions && !canApprove)
    val denyOnlyReason: String get() = review?.unavailable?.takeIf { it.isNotBlank() }
        ?: if (isEmailWithoutReview) "This computer can't show the whole email. Update Allternit on it to read and approve emails here."
        else "The whole message can't be shown here, so it can't be approved. Deny it and ask the bot to send it again."
    /** The only rule for Approve on a row or card. */
    val approvesInline: Boolean get() = approveInline == true && canApprove && review == null && !isPhoneAction && !isMailSend && !isDenyOnly
    /** Answered on a review screen, never from the row. A ready draft is answered on its own card, which shows all of it. */
    val needsReviewScreen: Boolean get() = isPhoneAction || isMailSend || review != null || isDenyOnly ||
        (kind != "ready_action" && primaryAction == "approve" && canApprove && !approvesInline)
    /** The hold id behind an `approval:<id>` item. */
    val holdId: String get() = if (id.startsWith("approval:")) id.removePrefix("approval:") else id

    /** The kernel approval behind a `resolve` Ready card. */
    data class ReadyKernel(val requestId: String, val actionSummary: String?, val actionClass: String?, val humanOnly: Boolean, val trustHost: String? = null)

    /** `detail.deviceWrite`: the method (`device.calendar.create` ...) and the full params. Never logged. */
    data class DeviceWrite(val method: String?, val params: JsonObject, val payloadHash: String?, val expiresAt: String?)

    /** `detail.textSend` of a held text (contract section 5.1). Nothing here is ever logged. */
    data class TextSend(
        val jobId: String?,
        val conversationTitle: String?,
        val isGroup: Boolean,
        val groupLabel: String?,
        /** imessage or sms. */
        val channel: String?,
        val text: String?,
        val payloadHash: String?,
        val expiresAt: String?,
    )

    /** `detail.messagesAccess` (contract section 6.1): who asks, for what, until when. */
    data class MessagesAccess(val client: String?, val principal: String?, val scopes: List<String>, val expiresAt: String?)

    /** `detail.phone` of a phone hold (every field optional). */
    data class PhoneHold(
        val phoneName: String?,
        val app: String?,
        val intent: String?,
        val goal: String?,
        val to: String?,
        val text: String?,
        val element: String?,
        val step: Int?,
        val tool: String? = null,
    )

    companion object {
        fun from(o: JsonObject): InboxItem? {
            val primary = o["primary"] as? JsonObject
            val provenance = o["provenance"] as? JsonObject
            val phone = ((o["detail"] as? JsonObject)?.get("phone") as? JsonObject)?.let { p ->
                PhoneHold(
                    phoneName = p.s("phoneName"),
                    app = p.s("app"),
                    intent = p.s("intent"),
                    goal = p.s("goal"),
                    to = p.s("to"),
                    text = p.s("text"),
                    element = (p["element"] as? JsonObject)?.s("label"),
                    step = (p["step"] as? JsonPrimitive)?.intOrNull,
                    tool = p.s("tool"),
                )
            }
            val textSend = ((o["detail"] as? JsonObject)?.get("textSend") as? JsonObject)?.let { t ->
                TextSend(
                    jobId = t.s("jobId"),
                    conversationTitle = t.s("conversationTitle"),
                    isGroup = (t["isGroup"] as? JsonPrimitive)?.booleanOrNull == true,
                    groupLabel = t.s("groupLabel"),
                    channel = t.s("channel"),
                    text = t.s("text"),
                    payloadHash = t.s("payloadHash"),
                    expiresAt = t.s("expiresAt"),
                )
            }
            val deviceWrite = ((o["detail"] as? JsonObject)?.get("deviceWrite") as? JsonObject)?.let { d ->
                DeviceWrite(
                    method = d.s("method"),
                    params = (d["params"] as? JsonObject) ?: JsonObject(emptyMap()),
                    payloadHash = d.s("payloadHash"),
                    expiresAt = d.s("expiresAt"),
                )
            }
            val access = ((o["detail"] as? JsonObject)?.get("messagesAccess") as? JsonObject)?.let { m ->
                MessagesAccess(
                    client = m.s("client"),
                    principal = m.s("principal"),
                    scopes = (m["scopes"] as? JsonArray).orEmpty().mapNotNull { (it as? JsonPrimitive)?.contentOrNull },
                    expiresAt = m.s("expiresAt"),
                )
            }
            return InboxItem(
                id = o.s("id") ?: return null,
                kind = o.s("kind").orEmpty(),
                botId = o.s("botId").orEmpty(),
                botName = o.s("botName").orEmpty(),
                threadId = o.s("threadId"),
                person = o.s("person"),
                summary = displayName(o.s("summary")).orEmpty(),
                at = o.s("at").orEmpty(),
                primaryAction = primary?.s("action") ?: "open",
                primaryLabel = primary?.s("label") ?: "Open",
                actions = (o["actions"] as? JsonArray).orEmpty().mapNotNull { (it as? JsonPrimitive)?.contentOrNull },
                severity = o.s("severity"),
                attentionKind = o.s("attentionKind"),
                trust = provenance?.s("trust"),
                sourceKind = provenance?.s("sourceKind"),
                text = o.s("text"),
                contentHash = o.s("contentHash"),
                subkind = o.s("subkind"),
                phone = phone,
                ready = (o["ready"] as? JsonPrimitive)?.booleanOrNull == true,
                readySeq = (o["readySeq"] as? JsonPrimitive)?.intOrNull,
                readyAnswer = o.s("readyAnswer"),
                kernel = (o["kernel"] as? JsonObject)?.let { k ->
                    k.s("requestId")?.takeIf { it.isNotEmpty() }?.let {
                        ReadyKernel(it, k.s("actionSummary"), k.s("actionClass"), (k["humanOnly"] as? JsonPrimitive)?.booleanOrNull == true, k.s("trustHost")?.takeIf { it.isNotEmpty() })
                    }
                },
                card = o["card"] as? JsonObject,
                approveInline = (o["approveInline"] as? JsonPrimitive)?.booleanOrNull,
                fullText = (o["full"] as? JsonObject)?.s("text"),
                // A null or unreadable review is still a review item, one that can only be denied.
                review = if ("review" in o) SendReview(o.s("contentHash"), o["review"] as? JsonObject, (o["reviewUnavailable"] as? JsonObject)?.s("message")) else null,
                textSend = textSend,
                payloadHash = o.s("payloadHash") ?: textSend?.payloadHash ?: deviceWrite?.payloadHash,
                expiresAt = o.s("expiresAt") ?: textSend?.expiresAt ?: deviceWrite?.expiresAt ?: access?.expiresAt,
                messagesAccess = access,
                deviceWrite = deviceWrite,
            )
        }
    }
}

private fun JsonObject.s(key: String): String? = (this[key] as? JsonPrimitive)?.takeIf { it.isString }?.contentOrNull

// MARK: - Ready for you (OpenUI channels step 23; iOS InboxClient.fetchReady / markReadySeen)

/** `ready` of `GET /api/v1/inbox?scope=ready`: what the new-chat sequence and its show rule read. */
internal data class ReadyCounts(val count: Int, val newestSeq: Int, val seenSeq: Int) {
    /** Only when something waits that was not shown yet (`shouldShowReady`). */
    val shouldShow: Boolean get() = count > 0 && newestSeq > seenSeq
}

/** How a Ready item is answered (`readyAnswer` of Ready v2). */
internal enum class ReadyAnswerKind { Approve, Reply, Resolve, Open }

internal data class ReadyInbox(val items: List<InboxItem>, val counts: ReadyCounts)

/** The ready scan's calls on the user's runtime. Every failure is a quiet "nothing": an older runtime has no ready scope. */
/**
 * What an inbox approve answered: [failure] null = done, else the plain reason; [answerLine] is `result.answerLine`.
 * [closed]: it was decided before or may have gone out, so it is not offered again.
 */
internal class ApproveOutcome(val failure: String?, val answerLine: String? = null, val conflict: Boolean = false, val closed: Boolean = false)

internal class ReadyApi(private val backend: ChatBackend) {
    /** The scan's drafts, or null (older runtime, no computer, or any error): the new chat then shows nothing. */
    suspend fun fetch(): ReadyInbox? {
        val r = backend.runtimeJson("GET", "/api/v1/inbox?scope=ready&v=2") as? RuntimeCall.Ok ?: return null
        return parseReady(r.body)
    }

    /** Posts the seen marker; the runtime only moves it forward. 404 / 503 and any error end quietly (nothing to mark). */
    suspend fun markSeen(seq: Int) {
        backend.runtimeJson("POST", "/api/v1/inbox/ready/seen", buildJsonObject { put("seq", seq) }.toString())
    }

    /**
     * Approve pinned by the content hash; a 409 means the item changed since it was drafted. [ApproveOutcome.failure]
     * null = done, else the plain reason; [ApproveOutcome.answerLine] is the response's `result.answerLine`, if any.
     */
    suspend fun approve(id: String, contentHash: String?): ApproveOutcome = decide(id, contentHash, deny = false)

    /** Deny, pinned by the same content hash as Approve. */
    suspend fun deny(id: String, contentHash: String?): ApproveOutcome = decide(id, contentHash, deny = true)

    /** Reply card: the text goes to the bot thread (`agent-sessions/:id/messages`). Failure null = sent. */
    suspend fun reply(threadId: String, text: String): String? {
        val escaped = URLEncoder.encode(threadId, "UTF-8").replace("+", "%20")
        val body = buildJsonObject {
            put("text", text)
            put("metadata", buildJsonObject { put("time_zone", java.util.TimeZone.getDefault().id) })
        }
        return failureOf(backend.runtimeJson("POST", "/api/v1/agent-sessions/$escaped/messages", body.toString()), null)
    }

    /** Resolve card: answers the kernel approval through the relay's resolve route. Failure null = done. */
    suspend fun resolve(requestId: String, approve: Boolean): String? {
        val match = KernelApprovalClient.list()?.firstOrNull { it.requestId == requestId }
            ?: return "That request is no longer waiting."
        return when (val r = KernelApprovalClient.resolve(match, approve)) {
            KernelResolve.Done -> null
            is KernelResolve.Failed -> r.message
        }
    }

    private suspend fun decide(id: String, contentHash: String?, deny: Boolean): ApproveOutcome {
        com.allternit.core.api.ActivityClient.track("approval.answered", "decision" to (if (deny) "deny" else "approve"))
        val body = buildJsonObject {
            put("surface", "app")
            if (deny) put("decision", "deny")
            contentHash?.takeIf { it.isNotEmpty() }?.let { put("contentHash", it) }
        }
        val escaped = URLEncoder.encode(id, "UTF-8").replace("+", "%20")
        val r = backend.runtimeJson("POST", "/api/v1/inbox/$escaped/approve", body.toString(), headers = if (deny) emptyMap() else personProof())
        sendProblem(r, approve = !deny)?.let { return ApproveOutcome(it.message, closed = it.isClosed) }
        // Answered somewhere else: never shown as approved.
        if (!deny && (r as? RuntimeCall.Http)?.status == 404) return ApproveOutcome("Already handled", closed = true)
        val line = ((r as? RuntimeCall.Ok)?.body as? JsonObject)?.let { it["result"] as? JsonObject }
            ?.let { (it["answerLine"] as? JsonPrimitive)?.contentOrNull }?.trim()?.takeIf { it.isNotEmpty() }
        return ApproveOutcome(failureOf(r, "That changed since it was drafted. Skip it for now."), line, conflict = (r as? RuntimeCall.Http)?.status == 409)
    }

    suspend fun snooze(id: String): String? = post(id, "snooze", buildJsonObject { put("minutes", 60) })

    suspend fun dismiss(id: String): String? = post(id, "dismiss", JsonObject(emptyMap()))

    /** `POST /api/v1/inbox/:id/:verb`. A 404 means it was handled elsewhere: not a failure. */
    private suspend fun post(id: String, verb: String, body: JsonObject, conflict: String? = null): String? {
        val escaped = URLEncoder.encode(id, "UTF-8").replace("+", "%20")
        return failureOf(backend.runtimeJson("POST", "/api/v1/inbox/$escaped/$verb", body.toString()), conflict)
    }

    private fun failureOf(r: RuntimeCall, conflict: String?): String? {
        return when (r) {
            is RuntimeCall.Ok -> null
            is RuntimeCall.Http -> when {
                r.status == 404 -> null
                isWidenOnPhone(r.code, r.message) -> WIDEN_ON_PHONE_TEXT
                r.status == 409 && conflict != null -> conflict
                else -> statusSentence(r.status) ?: FriendlyErrorMessage.from(r.message ?: "", "update that item")
            }
            RuntimeCall.NoComputer -> NoComputerCopy.DETAIL
            is RuntimeCall.Failed -> r.message
        }
    }

    companion object {
        /**
         * `{ items, ready: { count, newestSeq, seenSeq }, kinds }`. A row that does not parse is left out. Without `kinds`
         * the answer is v1: every item keeps today's approve card (its `readyAnswer` is dropped). Without `ready` there
         * is nothing to show (null), like the web: counts are never derived on the client.
         */
        fun parseReady(body: kotlinx.serialization.json.JsonElement): ReadyInbox? {
            val root = body as? JsonObject ?: return null
            val c = root["ready"] as? JsonObject ?: return null
            fun n(key: String) = (c[key] as? JsonPrimitive)?.intOrNull
            val count = n("count") ?: return null
            val v2 = root["kinds"] is JsonArray
            val items = (root["items"] as? JsonArray).orEmpty().mapNotNull { (it as? JsonObject)?.let(InboxItem::from) }
                .map { if (v2 || it.readyAnswer == null) it else it.copy(readyAnswer = null) }
            return ReadyInbox(items, ReadyCounts(count, n("newestSeq") ?: 0, n("seenSeq") ?: 0))
        }
    }
}

// MARK: - Store (iOS InboxStore)

/**
 * "Needs you" state for the drawer's Inbox button and sheet (web src/lib/inbox/inbox-store.ts).
 * An action removes the row at once; a failure puts it back with the reason. Calls go to the
 * user's computer through the relay (iOS InstanceConnection.runtimeAPIData).
 */
internal class InboxStore(internal val backend: ChatBackend) {
    /** Ready-for-you drafts (`scope=ready`), listed first and drawn as answer cards. */
    var readyItems by mutableStateOf<List<InboxItem>>(emptyList())
        private set

    /** The rows under the ready cards: a ready item is shown once. */
    val plainItems: List<InboxItem> get() {
        val ready = readyItems.map { it.id }.toSet()
        return items.filter { it.id !in ready && !it.isReady }
    }

    /** What the drawer's badge counts: the needs-you rows plus the ready cards that are not among them. */
    val badgeCount: Int get() = plainItems.size + readyItems.size

    private val ready = ReadyApi(backend)

    /** The inbox hooks of one ready card: later = snooze, dismiss, and approve pinned by the content hash. */
    fun readyHooks(item: InboxItem, scope: kotlinx.coroutines.CoroutineScope): AnswerCardHooks = AnswerCardHooks(
        onInbox = { action ->
            scope.launch {
                val later = action.role == "later"
                val failure = if (later) ready.snooze(item.id) else ready.dismiss(item.id)
                if (failure == null) removeLocally(item.id) else failures[item.id] = failure
            }
        },
        approve = { action ->
            val out = ready.approve(item.id, action.contentHash ?: item.contentHash)
            if (out.failure != null) {
                if (out.closed) {
                    removeLocally(item.id)
                    refresh()
                    notice = out.failure
                }
                throw IllegalStateException(out.failure)
            }
            removeLocally(item.id)
            out.answerLine
        },
    )
    var items by mutableStateOf<List<InboxItem>>(emptyList())
        private set
    var hasLoaded by mutableStateOf(false)
        private set
    /** false when the computer's runtime has no inbox yet (404), or there is no computer. */
    var isAvailable by mutableStateOf(true)
        private set
    var error by mutableStateOf<String?>(null)
        private set
    /** True when the last answer was "no computer" (no device, 428, compute_required), not a timeout. */
    var noComputer by mutableStateOf(false)
        private set
    /** AllternitOS kernel approvals waiting on you (cloud relay, not the computer's inbox). */
    var kernelItems by mutableStateOf<List<KernelApproval>>(emptyList())
        private set
    /** Shell IA D2-16f: the cloud receipt chain, newest first (the "Done" section). */
    var receipts by mutableStateOf<List<KernelReceipt>>(emptyList())
        private set
    var receiptsLoaded by mutableStateOf(false)
        private set
    var receiptsNext by mutableStateOf<Long?>(null)
        private set
    var receiptsLoad by mutableStateOf<ReceiptsLoad>(ReceiptsLoad.Idle)
        private set
    var receiptVerify by mutableStateOf<KernelVerify?>(null)
        private set
    var receiptVerifying by mutableStateOf(false)
        private set
    /** A receipt for the approval you just answered; the Island strip shows it once, then [clearReceiptNotice]. */
    var receiptNotice by mutableStateOf<ReceiptNotice?>(null)
        private set
    fun clearReceiptNotice() { receiptNotice = null }

    /** First page (replaces the list) or, with [more], the next page. A failure keeps what is shown and says why. */
    suspend fun loadReceipts(more: Boolean = false) {
        if (receiptsLoad is ReceiptsLoad.Loading) return
        receiptsLoad = ReceiptsLoad.Loading
        KernelReceiptClient.list(before = if (more) receiptsNext else null).fold(
            onSuccess = { page ->
                val seen = if (more) receipts.map { it.receiptId }.toSet() else emptySet()
                receipts = if (more) receipts + page.receipts.filterNot { it.receiptId in seen } else page.receipts
                receiptsNext = page.nextBefore
                receiptsLoaded = true
                receiptsLoad = ReceiptsLoad.Idle
            },
            onFailure = { receiptsLoaded = true; receiptsLoad = ReceiptsLoad.Failed(it.message ?: "That didn't load. Try again.") },
        )
    }

    /** "Check the record": on demand only. */
    suspend fun verifyReceipts() {
        if (receiptVerifying) return
        receiptVerifying = true
        receiptVerify = KernelReceiptClient.verify()
        receiptVerifying = false
    }

    val failures = mutableStateMapOf<String, String>()
    val busy = mutableStateMapOf<String, Boolean>()
    /** What became of an answer whose row has left the list (it may have gone out, or was decided before). */
    var notice by mutableStateOf<String?>(null)

    /**
     * Answers one kernel approval. The row leaves only after the relay accepts; a failure returns the
     * plain reason to the detail sheet. A request that ran out of time also leaves the list (iOS).
     */
    suspend fun resolveKernel(approval: KernelApproval, approve: Boolean): String? =
        when (val r = KernelApprovalClient.resolve(approval, approve)) {
            KernelResolve.Done -> {
                kernelItems = kernelItems.filterNot { it.id == approval.id }
                // D2-16f: a receipt for this request, only if the list returns a row for it; otherwise the strip stays quiet.
                receiptNotice = KernelReceiptClient.list(limit = 20).getOrNull()?.let { receiptFor(it, approval.requestId) }
                null
            }
            is KernelResolve.Failed -> {
                if (r.expired) kernelItems = kernelItems.filterNot { it.id == approval.id }
                r.message
            }
        }

    /**
     * Only the kernel approvals (one cloud GET), for the Island strip's "Needs you" between Inbox refreshes
     * (Shell IA D2-16j). A failure keeps the last list.
     */
    suspend fun refreshKernel() {
        KernelApprovalClient.list()?.let { kernelItems = it }
    }

    suspend fun refresh() {
        // Kernel approvals come from the cloud, not the computer's runtime inbox; a failure leaves the last list.
        KernelApprovalClient.list()?.let { kernelItems = it }
        // Ready drafts (an older runtime has none: null).
        readyItems = ReadyApi(backend).fetch()?.items.orEmpty().filter { it.isReady && it.card != null }
        when (val r = backend.runtimeJson("GET", "/api/v1/inbox?scope=needs_you")) {
            is RuntimeCall.Ok -> {
                items = ((r.body as? JsonObject)?.get("needsYou") as? JsonArray).orEmpty()
                    .mapNotNull { (it as? JsonObject)?.let(InboxItem::from) }
                    // `kernel:<request_id>` rows are answered through the relay (kernelItems); the generic verb answers 409.
                    .filterNot { it.id.startsWith("kernel:") }
                isAvailable = true
                noComputer = false
                error = null
            }
            RuntimeCall.NoComputer -> {
                items = emptyList()
                isAvailable = false
                noComputer = true
                error = null
            }
            is RuntimeCall.Http -> if (r.status == 428 || isComputeGateText(r.message)) {
                items = emptyList()
                isAvailable = false
                noComputer = true
                error = null
            } else if (r.status == 404) {
                items = emptyList()
                isAvailable = false
                error = null
            } else {
                // Also a 503: the last list stays.
                error = statusSentence(r.status) ?: FriendlyErrorMessage.from(r.message ?: "", "load the inbox")
            }
            is RuntimeCall.Failed -> if (isComputeGateText(r.message)) {
                // 428 / compute_required: no computer is connected, which is not a timeout.
                items = emptyList()
                isAvailable = false
                noComputer = true
                error = null
            } else error = r.message
        }
        hasLoaded = true
    }

    /** `POST /api/v1/inbox/:id/:verb`. */
    private suspend fun post(id: String, verb: String, body: JsonObject): RuntimeCall {
        val escaped = URLEncoder.encode(id, "UTF-8").replace("+", "%20")
        return backend.runtimeJson("POST", "/api/v1/inbox/$escaped/$verb", body.toString(), headers = if (verb == "approve" && "decision" !in body) personProof() else emptyMap())
    }

    /** A 404 means it was already handled elsewhere: not a failure. */
    private fun failureOf(r: RuntimeCall): String? = when (r) {
        is RuntimeCall.Ok -> null
        is RuntimeCall.Http -> if (r.status == 404) null else statusSentence(r.status) ?: FriendlyErrorMessage.from(r.message ?: "", "update that item")
        RuntimeCall.NoComputer -> NoComputerCopy.DETAIL
        is RuntimeCall.Failed -> r.message
    }

    /** One item, also when it was dismissed or snoozed: null once it is decided, a failure when that is not known. */
    suspend fun stillWaiting(id: String): Result<InboxItem?> = when (val r = backend.waitingItem(id)) {
        is RuntimeCall.Ok -> Result.success((r.body as? JsonObject)?.let(InboxItem::from))
        else -> Result.failure(IllegalStateException("unknown"))
    }

    /** Reads the list again after an answer that did not end as asked. True when the item is not offered again. */
    suspend fun settle(id: String, problem: SendProblem): Boolean {
        if (problem is SendProblem.PersonOnly) return false
        if (problem.isClosed) {
            removeLocally(id)
            refresh()
            return true
        }
        refresh()
        val gone = stillWaiting(id).fold(onSuccess = { it == null }, onFailure = { false })
        if (gone) removeLocally(id)
        return gone
    }

    suspend fun act(item: InboxItem, verb: String, body: JsonObject = JsonObject(emptyMap())) {
        if (busy[item.id] == true) return
        busy[item.id] = true
        failures.remove(item.id)
        val index = items.indexOfFirst { it.id == item.id }
        items = items.filterNot { it.id == item.id }
        val r = post(item.id, verb, body)
        // A resend can go out twice as easily as an approve.
        val problem = if (verb == "approve" || verb == "retry") sendProblem(r, approve = "decision" !in body) else null
        val failure = if (problem?.isClosed == true) null else problem?.message ?: failureOf(r)
        if (failure != null) {
            items = items.toMutableList().apply { if (index >= 0) add(minOf(index, size), item) else add(item) }
            failures[item.id] = failure
        }
        if (problem != null && settle(item.id, problem)) {
            notice = problem.message
            // The computer still lists it: the message stays with the row.
            if (items.any { it.id == item.id }) failures[item.id] = problem.message else failures.remove(item.id)
        }
        busy.remove(item.id)
    }

    /** A notification or the Review pane already answered this item. */
    fun removeLocally(id: String) {
        items = items.filterNot { it.id == id }
        readyItems = readyItems.filterNot { it.id == id }
    }

    // MARK: Phone holds (iOS PhoneTaskClient.hold / crop, PhoneHoldReviewView.decide)

    /** `GET /api/v1/phones/holds/:id` state: pending, approved, denied, changed, expired; "gone" on 404. Null when unknown. */
    suspend fun holdState(holdId: String): String? {
        val escaped = URLEncoder.encode(holdId, "UTF-8").replace("+", "%20")
        return when (val r = backend.runtimeJson("GET", "/api/v1/phones/holds/$escaped")) {
            is RuntimeCall.Ok -> when (val raw = (r.body as? JsonObject)?.s("state")) {
                "approved" -> "approved"
                "denied", "rejected" -> "denied"
                "changed" -> "changed"
                "expired" -> "expired"
                else -> if (raw == null) null else "pending"
            }
            is RuntimeCall.Http -> if (r.status == 404) "gone" else null
            else -> null
        }
    }

    /** The review image (`GET /api/v1/phones/holds/:id/crop`); null when there is none or it can't load. */
    suspend fun crop(holdId: String): android.graphics.Bitmap? {
        val escaped = URLEncoder.encode(holdId, "UTF-8").replace("+", "%20")
        val (status, bytes) = backend.runtimeBytes("/api/v1/phones/holds/$escaped/crop", "image/*") ?: return null
        if (status != 200 || bytes.isEmpty()) return null
        return android.graphics.BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
    }

    /** Approve (with the hash the pane showed) or deny from the Review pane. */
    sealed interface Decision {
        data object Done : Decision
        /** 409 with the runtime's code: `changed`, `expired`, `review_required` or `full_text_missing`. */
        data class Conflict(val code: String?) : Decision
        /** 404: answered on another screen. */
        data object Gone : Decision
        /** Decided before, or it may have gone out: the computer's message, and no second try. */
        data class Closed(val message: String) : Decision
        data class Failed(val message: String) : Decision
    }

    suspend fun decideReviewed(item: InboxItem, approve: Boolean): Decision {
        val escaped = URLEncoder.encode(item.id, "UTF-8").replace("+", "%20")
        // docs/contracts/CONTRACT-need-you.md section 3: the full review surface and the hash it showed.
        val body = if (approve) buildJsonObject {
            put("decision", "approve")
            put("surface", "android_sheet")
            item.contentHash?.takeIf { it.isNotEmpty() }?.let { put("contentHash", it) }
        } else buildJsonObject { put("decision", "deny") }
        val r = backend.runtimeJson("POST", "/api/v1/inbox/$escaped/approve", body.toString(), headers = if (approve) personProof() else emptyMap())
        sendProblem(r, approve)?.let { return if (settle(item.id, it)) Decision.Closed(it.message) else Decision.Failed(it.message) }
        return when (r) {
            is RuntimeCall.Ok -> Decision.Done.also { removeLocally(item.id) }
            is RuntimeCall.Http -> when (r.status) {
                409 -> Decision.Conflict(r.code ?: r.message)
                404 -> Decision.Gone.also { removeLocally(item.id) }
                else -> Decision.Failed(statusSentence(r.status) ?: FriendlyErrorMessage.from(r.message ?: "", "answer that"))
            }
            RuntimeCall.NoComputer -> Decision.Failed(NoComputerCopy.DETAIL)
            is RuntimeCall.Failed -> Decision.Failed(r.message)
        }
    }

    /** Approve on a row the computer marked `approveInline`, pinned by the hash of what it showed. */
    suspend fun approveInline(item: InboxItem) {
        if (!item.approvesInline) return
        act(item, "approve", buildJsonObject {
            put("surface", "app")
            item.contentHash?.takeIf { it.isNotEmpty() }?.let { put("contentHash", it) }
        })
    }
    suspend fun deny(item: InboxItem) = act(item, "approve", buildJsonObject { put("decision", "deny") })
    /** Also how a held message from an outside agent is refused. */
    suspend fun dismiss(item: InboxItem) = act(item, "dismiss")
    suspend fun retry(item: InboxItem) = act(item, "retry")
    suspend fun snooze(item: InboxItem, minutes: Int = 60) = act(item, "snooze", buildJsonObject { put("minutes", minutes) })
}

// MARK: - Sheet (iOS InboxSheet)

/** Later choices: label and minutes. Tomorrow = the next 9:00 local (web laterOptions). */
internal fun inboxLaterOptions(now: java.time.LocalDateTime = java.time.LocalDateTime.now()): List<Pair<String, Int>> {
    var next = now.toLocalDate().atTime(9, 0)
    if (!next.isAfter(now)) next = next.plusDays(1)
    val minutes = maxOf(1L, java.time.Duration.between(now, next).toMinutes()).toInt()
    return listOf("30 min" to 30, "1 hour" to 60, "3 hours" to 180, "Tomorrow" to minutes)
}

/** Summaries past this many characters, or with line breaks, are clamped to three lines with "See full". */
private const val INBOX_CLAMP_CHARS = 150

@Composable
internal fun rememberReducedMotion(): Boolean {
    val ctx = LocalContext.current
    return remember { runCatching { android.provider.Settings.Global.getFloat(ctx.contentResolver, android.provider.Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f }.getOrDefault(false) }
}

private val kindWords = mapOf(
    "email_draft" to "Email", "approval" to "Approval", "held_send" to "Held message", "thread" to "Waiting",
    "missed_call" to "Missed call", "unanswered" to "Unanswered", "failed_send" to "Not delivered",
    "assigned_task" to "Assigned to you", "vendor_result" to "Vendor result", "memory_import" to "Memory", "attention" to "Needs fixing",
    "suggestion" to "Suggested", "factory_approval" to "Factory approval", "gizzi_permission" to "Permission",
)

private val trustWords = mapOf(
    "owner" to "you", "team" to "your team", "contact" to "a contact", "vendorbot" to "a Connected bot",
    "vendor_bot" to "a Connected bot", "tooloutput" to "a tool result", "tool_output" to "a tool result",
    "web" to "a web page", "stranger" to "someone you do not know",
)

/** iOS InboxRow.ago: "now", "5m", "3h", "2d". */
internal fun inboxAgo(iso: String, now: Long = System.currentTimeMillis()): String {
    val at = runCatching { OffsetDateTime.parse(iso).toInstant().toEpochMilli() }.getOrNull() ?: return ""
    val minutes = ((now - at) / 60_000).coerceAtLeast(0)
    if (minutes < 1) return "now"
    if (minutes < 60) return "${minutes}m"
    val hours = Math.round(minutes / 60.0)
    return if (hours < 24) "${hours}h" else "${Math.round(hours / 24.0)}d"
}

/**
 * The drawer's Inbox, "Needs you": everything across the bots that waits on you, with the main
 * action on the row. Swipe right for the main action, left for Snooze and Dismiss (iOS
 * swipeActions, same tints). [focusedId] is the item a link or
 * notification asked for. [onOpenBot] opens where the item lives; [onOpenSettings] opens Settings
 * for memories waiting to move to the Memory Drive.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun InboxSheet(
    store: InboxStore,
    focusedId: String? = null,
    focusedKernel: String? = null,
    onOpenBot: (String) -> Unit,
    onOpenSettings: () -> Unit,
    onOpenTasks: () -> Unit,
    onDismiss: () -> Unit,
) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var refreshing by remember { mutableStateOf(false) }
    var reviewing by remember { mutableStateOf<InboxItem?>(null) }
    /** A kernel approval open in its detail (the exact action, whole). */
    var kernelDetail by remember { mutableStateOf<KernelApproval?>(null) }
    // Team map (flag `team.map`, lane 38): approval rows get "Who approves this" (iOS FabricApprovalsView).
    val teamMapOn = com.allternit.core.api.FeatureFlags.isOn(LocalContext.current, com.allternit.core.api.FeatureFlags.TEAM_MAP)
    var teamMapOpen by remember { mutableStateOf(false) }
    /** The linked item when it is still waiting but was dismissed or snoozed, so the list leaves it out. */
    var hiddenItem by remember { mutableStateOf<InboxItem?>(null) }
    var focusChecked by remember { mutableStateOf(false) }
    LaunchedEffect(store) {
        store.refresh()
        store.loadReceipts()
        if (focusedId != null) {
            val listed = store.items.firstOrNull { it.id == focusedId }
            if (listed != null) {
                if (listed.needsReviewScreen) reviewing = listed
            } else if (focusedId.startsWith("kernel:")) {
                focusChecked = true
            } else {
                // Not known when this fails: say nothing rather than "Already handled".
                store.stillWaiting(focusedId).onSuccess { item ->
                    hiddenItem = item
                    focusChecked = true
                    if (item != null && (item.needsReviewScreen || item.approvesInline)) reviewing = item
                }
            }
        }
        // A KERNEL_APPROVAL push lands here: open its detail to read the action.
        focusedKernel?.let { key -> kernelDetail = store.kernelItems.firstOrNull { it.id == key } }
    }
    // Items that arrive while the sheet is open wait behind "Show N new" so the list does not jump
    // under the finger. Urgent items and the one a link points at show at once.
    var known by remember { mutableStateOf<Set<String>?>(null) }
    LaunchedEffect(store.hasLoaded) { if (store.hasLoaded && known == null) known = store.items.map { it.id }.toSet() }
    val knownIds = known
    val held = if (knownIds == null) emptyList() else store.plainItems.filter { it.id !in knownIds && !it.isCritical && it.id != focusedId }
    val shownItems = if (held.isEmpty()) store.plainItems else store.plainItems.filterNot { it in held }
    val focusedIsGone = store.hasLoaded && store.error == null && when {
        focusedKernel != null -> store.kernelItems.none { it.id == focusedKernel }
        focusedId != null -> focusChecked && hiddenItem == null && store.items.none { it.id == focusedId }
        else -> false
    }
    // The title docks into the bar as the list scrolls (iOS DockingTitleList / DockingTitleScrollView). The list
    // state lives here so the sheet can read it; the state pages (loading, no computer, error, caught up) never
    // dock, so a list scrolled before it emptied does not leave the title docked over them.
    val listState = rememberLazyListState()
    // Same test as the list branch below: any regular or kernel row, and a computer or kernel rows to show.
    val waiting = store.plainItems.size + store.readyItems.size + store.kernelItems.size
    val listShown = store.hasLoaded && waiting > 0 && (store.isAvailable || store.kernelItems.isNotEmpty())
    val listDock = rememberDockOffset(listState)
    val dockScroll: () -> Float = remember(listShown, listDock) { if (listShown) listDock else ({ 0f }) }
    // "N waiting" under the docked title (CONTRACT A1); none while loading, unavailable, errored or empty (iOS barSubtitle).
    val barSubtitle = if (listShown && store.error == null) "$waiting waiting" else null

    fun open(item: InboxItem) {
        onDismiss()
        when (item.kind) {
            "assigned_task" -> onOpenTasks()
            "memory_import" -> onOpenSettings()
            else -> onOpenBot(item.botId)
        }
    }

    fun primary(item: InboxItem) {
        if (item.isFlowStep) { reviewing = item; return }
        when {
            item.needsReviewScreen -> reviewing = item
            item.primaryAction == "approve" && item.approvesInline -> scope.launch { store.approveInline(item) }
            item.primaryAction == "retry" && item.canRetry -> scope.launch { store.retry(item) }
            else -> open(item)
        }
    }

    LibrarySheet(
        title = "Needs you",
        testTag = "inboxSheet",
        onDismiss = onDismiss,
        trailing = LibrarySheetAction("Done", bold = true, testTag = "inboxDone", onClick = onDismiss),
        dockScroll = dockScroll,
        barSubtitle = barSubtitle,
    ) {
        // Ready cards may carry a card app: the layer holds their views and gives each card its own inbox hooks.
        val hooksFor = remember(store) {
            { key: String -> store.readyItems.firstOrNull { readyCardKey(it) == key }?.let { store.readyHooks(it, scope) } }
        }
        com.allternit.feature.chat.McpAppHostLayer(backend = store.backend, modifier = Modifier.fillMaxWidth().fillMaxHeight(0.92f), hooksFor = hooksFor) {
        Box(Modifier.fillMaxSize()) {
            when {
                !store.hasLoaded -> Column(Modifier.fillMaxSize(), verticalArrangement = Arrangement.Center, horizontalAlignment = Alignment.CenterHorizontally) {
                    CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp, color = c.textSecondary)
                    Text("Checking what needs you…", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.padding(top = 12.dp))
                }
                !store.isAvailable && store.kernelItems.isEmpty() -> FriendlyState(
                    style = FriendlyStyle.Offline,
                    title = if (store.noComputer) NoComputerCopy.TITLE else "No inbox on this computer yet",
                    message = if (store.noComputer) NoComputerCopy.DETAIL else "The inbox comes from your computer. Connect one, or update Allternit on it, to see what needs you.",
                    art = if (store.noComputer) com.allternit.core.design.EmptyArtKind.ConnectScene else com.allternit.core.design.EmptyArtKind.Envelope,
                    modifier = Modifier.align(Alignment.Center).padding(20.dp),
                ) { Icon(painterResource(DesignR.drawable.ph_desktop), contentDescription = null, tint = c.textSecondary) }
                store.error != null && store.plainItems.isEmpty() && store.readyItems.isEmpty() && store.kernelItems.isEmpty() -> FriendlyState(
                    style = FriendlyStyle.Error,
                    title = "Couldn't load the inbox",
                    message = store.error.orEmpty(),
                    actionTitle = "Retry",
                    onAction = { scope.launch { store.refresh() } },
                    modifier = Modifier.align(Alignment.Center).padding(20.dp),
                ) { Icon(painterResource(DesignR.drawable.ph_warning), contentDescription = null, tint = c.textSecondary) }
                store.plainItems.isEmpty() && store.readyItems.isEmpty() && store.kernelItems.isEmpty() -> {
                    // Team approvals live on the runtime's team store, not in the inbox list,
                    // so they still show when the inbox itself is empty.
                    androidx.compose.foundation.layout.Column(Modifier.fillMaxSize()) {
                        Spacer(Modifier.height(INBOX_TITLE_ROOM))
                        if (teamMapOn) com.allternit.feature.bots.TeamAsksSection(reloadKey = refreshing)
                        Box(Modifier.fillMaxWidth().weight(1f)) {
                            FriendlyState(
                                style = FriendlyStyle.Empty,
                                title = if (focusedIsGone) "Already handled" else "You're all caught up",
                                message = "Approvals, held messages, missed calls, unanswered people and anything that failed show up here.",
                                modifier = Modifier.align(Alignment.Center).padding(20.dp).testTag("inboxEmpty"),
                                art = com.allternit.core.design.EmptyArtKind.Bell,
                            ) { Icon(painterResource(com.allternit.core.design.R.drawable.ph_bell_slash), contentDescription = null, tint = c.textSecondary) }
                        }
                    }
                }
                else -> PullToRefreshBox(
                    isRefreshing = refreshing,
                    onRefresh = {
                        scope.launch {
                            refreshing = true
                            store.refresh()
                            refreshing = false
                        }
                    },
                    modifier = Modifier.fillMaxSize(),
                ) {
                    LaunchedEffect(store.items.size) {
                        val i = store.items.indexOfFirst { it.id == focusedId }
                        // + 1: the title-room item sits before the rows.
                        if (i >= 0) listState.scrollToItem(i + 1)
                    }
                    LazyColumn(Modifier.fillMaxSize().testTag("inboxList"), state = listState) {
                        // Room for the big title and its grey "N waiting" line; it flies into the bar as this scrolls.
                        item(key = "titleRoom") { Spacer(Modifier.height(if (barSubtitle != null) INBOX_TITLE_ROOM_WITH_LINE else INBOX_TITLE_ROOM)) }
                        if (focusedIsGone) item(key = "handled") {
                            Text(
                                "Already handled",
                                color = c.textSecondary,
                                fontSize = 13.sp,
                                textAlign = TextAlign.Center,
                                modifier = Modifier.fillMaxWidth().padding(vertical = 8.dp).semantics { contentDescription = "That item was already handled" },
                            )
                        }
                        if (held.isNotEmpty()) item(key = "newPill") {
                            Box(Modifier.fillMaxWidth().padding(vertical = 8.dp), contentAlignment = Alignment.Center) {
                                InboxButton(title = "Show ${held.size} new", prominent = true, enabled = true, testTag = "inboxShowNew") {
                                    known = (known ?: emptySet()) + held.map { it.id }
                                }
                            }
                        }
                        items(store.readyItems, key = { "ready:" + it.id }) { item ->
                            ReadyInboxRow(item = item, store = store, failure = store.failures[item.id])
                            HorizontalDivider(color = c.borderSubtle, modifier = Modifier.padding(start = 20.dp))
                        }
                        if (teamMapOn) item(key = "teamAsks") { com.allternit.feature.bots.TeamAsksSection(reloadKey = refreshing) }
                        items(store.kernelItems, key = { "kernel:" + it.id }) { approval ->
                            KernelApprovalRow(approval = approval, focused = approval.id == focusedKernel, onOpen = { kernelDetail = approval })
                            HorizontalDivider(color = c.borderSubtle, modifier = Modifier.padding(start = 20.dp))
                        }
                        items(shownItems, key = { it.id }) { item ->
                            InboxEntry(
                                item = item,
                                primaryTitle = if (item.needsReviewScreen) "Review" else item.primaryLabel,
                                store = store,
                                focused = item.id == focusedId,
                                onPrimary = { primary(item) },
                                onDeny = { scope.launch { if (item.isPeerHeld) store.dismiss(item) else store.deny(item) } },
                                onSnooze = { scope.launch { store.snooze(item) } },
                                onDismissItem = { scope.launch { store.dismiss(item) } },
                                onLater = { minutes -> scope.launch { store.snooze(item, minutes) } },
                                onWhoApproves = if (teamMapOn && item.isApprovalKind) ({ teamMapOpen = true }) else null,
                            )
                            HorizontalDivider(color = c.borderSubtle, modifier = Modifier.padding(start = 20.dp))
                        }
                        doneSection(
                            receipts = store.receipts, loaded = store.receiptsLoaded, load = store.receiptsLoad, nextBefore = store.receiptsNext,
                            verify = store.receiptVerify, verifying = store.receiptVerifying,
                            onMore = { scope.launch { store.loadReceipts(more = true) } },
                            onVerify = { scope.launch { store.verifyReceipts() } },
                        )
                        item(key = "foot") { Spacer(Modifier.heightIn(min = 24.dp)) }
                    }
                }
            }
        }
        }
    }

    // A task's texts, calls and app actions have their own review (InboxFlowStep.kt).
    reviewing?.takeIf { it.isFlowStep }?.let { item -> FlowStepReview(item, store, onClose = { reviewing = null }); return }
    reviewing?.let { item ->
        if (item.isDenyOnly && !item.isMessagesAccess) SendReviewSheet(item = item, store = store, onClose = { reviewing = null })
        else if (item.isMessagesAccess) MessagesAccessSheet(item = item, store = store, onClose = { reviewing = null })
        else if (item.isDeviceWrite) DeviceWriteReviewSheet(item = item, store = store, onClose = { reviewing = null })
        else if (item.isTextSend && item.textSend != null) TextHoldReviewSheet(item = item, store = store, onClose = { reviewing = null })
        else if (item.isPhoneAction && item.phone != null) PhoneHoldReviewSheet(item = item, store = store, onClose = { reviewing = null })
        else SendReviewSheet(item = item, store = store, onClose = { reviewing = null })
    }
    store.notice?.let { message ->
        AlertDialog(
            onDismissRequest = { store.notice = null },
            title = { Text("Needs you") },
            text = { Text(message) },
            confirmButton = { TextButton(onClick = { store.notice = null }) { Text("OK") } },
        )
    }
    kernelDetail?.let { approval ->
        KernelApprovalSheet(approval = approval, store = store, onClose = { kernelDetail = null })
    }
    if (teamMapOpen) com.allternit.feature.bots.TeamMapSheet(onDismiss = { teamMapOpen = false })
}

/** The card key of a ready item in the Inbox sheet's app layer. */
internal fun readyCardKey(item: InboxItem): String = "inbox-ready:" + item.id

/** A ready draft as its answer card; the card's buttons run through the inbox hooks (approve pinned by the hash, later = snooze, dismiss). */
@Composable
private fun ReadyInboxRow(item: InboxItem, store: InboxStore, failure: String?) {
    val c = AllternitTheme.colors
    Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 12.dp).testTag("inboxReady_${item.id}"), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(
            item.person?.let { "${item.botName} · $it" } ?: item.botName,
            color = c.textSecondary,
            fontSize = 12.sp,
        )
        item.card?.let { com.allternit.feature.chat.AnswerEnvelopeCard(it, store.backend, readyCardKey(item)) }
        if (failure != null) Text(failure, color = c.textSecondary, fontSize = 12.5.sp)
    }
}

// LibrarySheet's docking bar is 78 dp; the big title starts at 88 dp and is one 30 dp line, its resting grey line
// sits at 124 dp. The body starts under the bar, so it leaves this much room before the first row.
private val INBOX_TITLE_ROOM = 52.dp
private val INBOX_TITLE_ROOM_WITH_LINE = 76.dp

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun InboxRow(
    item: InboxItem,
    store: InboxStore,
    focused: Boolean,
    onPrimary: () -> Unit,
    onDeny: () -> Unit,
    onDone: () -> Unit,
    onLater: (Int) -> Unit,
    onWhoApproves: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    var laterOpen by remember(item.id) { mutableStateOf(false) }
    var full by remember(item.id) { mutableStateOf(false) }
    val clampable = item.summary.length > INBOX_CLAMP_CHARS || item.summary.contains('\n')
    val busy = store.busy[item.id] == true
    val label = when {
        item.isPeerHeld -> "Other agent"
        item.isTextSend -> "Approval · Text"
        item.isDeviceWrite -> "Approval · Mac"
        item.isMessagesAccess -> "Messages access"
        item.isPhoneAction -> "Approval · Phone"
        else -> kindWords[item.kind] ?: "Needs you"
    }.uppercase() + if (item.isCritical) " · URGENT" else ""
    val denyLabel = if (item.isMailSend) "Decline" else if (item.isTextSend) "Don't send" else if (item.isDeviceWrite) "Deny" else when (item.kind) {
        "email_draft" -> if (item.isDenyOnly) "Deny" else "Don't send"
        "suggestion" -> "Not now"
        else -> if (item.isPeerHeld) "Refuse" else "Deny"
    }
    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(if (focused) c.accentPrimary.copy(alpha = 0.12f).compositeOver(c.bgPrimary) else c.bgPrimary)
            .testTag("inboxRow${item.id}")
            .padding(start = 20.dp, end = 8.dp, top = 12.dp, bottom = 12.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(label, color = if (item.isCritical) AllternitStatic.StatusError else c.textSecondary, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
            Text(
                item.botName + (item.person?.let { " · $it" } ?: ""),
                color = c.textSecondary,
                fontSize = 11.sp,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            Text(inboxAgo(item.at), color = c.textSecondary, fontSize = 11.sp)
        }
        Text(item.summary, color = c.textPrimary, fontSize = 15.sp, maxLines = if (clampable && !full) 3 else Int.MAX_VALUE, overflow = TextOverflow.Ellipsis, modifier = Modifier.testTag("inboxSummary${item.id}"))
        if (clampable) Text(
            if (full) "See less" else "See full", color = c.textSecondary, fontSize = 12.sp,
            modifier = Modifier.clickable(role = Role.Button) { full = !full }.testTag("inboxSeeFull${item.id}").padding(vertical = 2.dp),
        )
        if (item.isPeerHeld && !item.text.isNullOrEmpty()) {
            Row(Modifier.padding(start = 2.dp)) {
                Box(Modifier.width(2.dp).heightIn(min = 18.dp).background(c.borderSubtle))
                Text(item.text, color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.padding(start = 8.dp))
            }
        }
        item.trust?.let { trust ->
            val who = trustWords[trust.lowercase()] ?: trust
            val kind = item.sourceKind?.let { " ($it)" }.orEmpty()
            Text("Why: this came from $who$kind.", color = c.textSecondary, fontSize = 13.sp)
        }
        if (item.isDenyOnly && !item.isMessagesAccess) Text(item.denyOnlyReason, color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.testTag("inboxDenyOnly${item.id}"))
        store.failures[item.id]?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 13.sp) }
        onWhoApproves?.let { open ->
            Text(
                "Who approves this", color = c.accentPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold,
                modifier = Modifier.heightIn(min = 44.dp).clickable(role = Role.Button) { Haptics.perform(view, Haptics.Kind.Tap); open() }
                    .semantics { contentDescription = "Who approves this. Opens the approver on the team map" }
                    .testTag("inboxWhoApproves${item.id}").padding(vertical = 12.dp),
            )
        }
        FlowRow(Modifier.padding(top = 2.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            if (!item.isDenyOnly || item.isMessagesAccess) InboxButton(
                title = if (busy) "Working…" else if (item.needsReviewScreen) "Review" else item.primaryLabel,
                prominent = true,
                enabled = !busy,
                testTag = "inboxPrimary${item.id}",
            ) {
                Haptics.perform(view, Haptics.Kind.Tap)
                onPrimary()
            }
            if (item.needsReviewScreen || (item.canApprove && item.primaryAction == "approve")) {
                InboxButton(title = denyLabel, prominent = false, enabled = !busy, testTag = "inboxDeny${item.id}", onClick = onDeny)
            }
            InboxButton(title = "Done", prominent = false, enabled = !busy, testTag = "inboxDone${item.id}") { Haptics.perform(view, Haptics.Kind.Tap); onDone() }
            InboxButton(title = "Later", prominent = false, enabled = !busy, testTag = "inboxLater${item.id}") { laterOpen = !laterOpen }
        }
        if (laterOpen) {
                FlowRow(Modifier.semantics { contentDescription = "Remind me in" }, horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                inboxLaterOptions().forEach { (label, minutes) ->
                    InboxButton(title = label, prominent = false, enabled = !busy, testTag = "inboxLater${minutes}${item.id}") { laterOpen = false; onLater(minutes) }
                }
            }
        }
    }
}

@Composable
internal fun InboxButton(title: String, prominent: Boolean, enabled: Boolean, testTag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(10.dp)
    Box(
        modifier = Modifier
            .clip(shape)
            .then(if (prominent) Modifier.background(if (enabled) c.accentPrimary else c.accentPrimary.copy(alpha = 0.5f)) else Modifier.border(1.dp, c.borderStrong, shape))
            .testTag(testTag)
            .clickable(enabled = enabled, role = Role.Button, onClick = onClick)
            .heightIn(min = 34.dp)
            .padding(horizontal = 14.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(title, color = if (prominent) c.onAccent else c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
    }
}

/**
 * One row with Done: the row collapses over 200 ms, then the item is dismissed; if the runtime
 * refuses, the store puts it back and the row opens again. Animator scale 0 = no motion.
 */
@Composable
private fun InboxEntry(
    item: InboxItem,
    primaryTitle: String,
    store: InboxStore,
    focused: Boolean,
    onPrimary: () -> Unit,
    onDeny: () -> Unit,
    onSnooze: () -> Unit,
    onDismissItem: () -> Unit,
    onLater: (Int) -> Unit,
    onWhoApproves: (() -> Unit)? = null,
) {
    val scope = rememberCoroutineScope()
    val reduced = rememberReducedMotion()
    var leaving by remember(item.id) { mutableStateOf(false) }
    val frac by animateFloatAsState(if (leaving) 0f else 1f, tween(if (reduced) 0 else 200), label = "inboxCollapse")
    Box(
        Modifier
            .layout { m, c ->
                val p = m.measure(c)
                layout(p.width, (p.height * frac).roundToInt()) { p.place(0, 0) }
            }
            .graphicsLayer { alpha = frac; clip = true },
    ) {
        InboxSwipeRow(
            item = item, primaryTitle = primaryTitle, store = store, focused = focused,
            onPrimary = onPrimary, onDeny = onDeny, onSnooze = onSnooze, onDismissItem = onDismissItem,
            onDone = {
                if (!leaving) {
                    leaving = true
                    scope.launch {
                        delay(if (reduced) 0L else 200L)
                        onDismissItem()
                        // A refused dismiss re-inserts the item; open the row again so it comes back.
                        delay(50)
                        leaving = false
                    }
                }
            },
            onLater = onLater,
            onWhoApproves = onWhoApproves,
        )
    }
}

private enum class SwipeSlot { Leading, Closed, Trailing }

/**
 * iOS `swipeActions`: swipe right to reveal the main action (accent), swipe left to reveal
 * Snooze (grey) and Dismiss (red). A revealed button acts on tap; the row's own buttons stay.
 */
@Composable
private fun InboxSwipeRow(
    item: InboxItem,
    primaryTitle: String,
    store: InboxStore,
    focused: Boolean,
    onPrimary: () -> Unit,
    onDeny: () -> Unit,
    onSnooze: () -> Unit,
    onDismissItem: () -> Unit,
    onDone: () -> Unit,
    onLater: (Int) -> Unit,
    onWhoApproves: (() -> Unit)? = null,
) {
    val c = AllternitTheme.colors
    val density = androidx.compose.ui.platform.LocalDensity.current
    val scope = rememberCoroutineScope()
    val slotPx = with(density) { 84.dp.toPx() }
    val state = remember(item.id) { AnchoredDraggableState(SwipeSlot.Closed) }
    LaunchedEffect(slotPx) {
        state.updateAnchors(
            DraggableAnchors {
                SwipeSlot.Leading at slotPx
                SwipeSlot.Closed at 0f
                SwipeSlot.Trailing at -2 * slotPx
            },
            state.targetValue,
        )
    }
    val fling = AnchoredDraggableDefaults.flingBehavior(state, { d: Float -> d * 0.5f }, Motion.standardSpring())
    val offset = state.offset.let { if (it.isNaN()) 0f else it }
    fun close(then: () -> Unit) {
        scope.launch { state.animateTo(SwipeSlot.Closed, Motion.standardSpring()) }
        then()
    }
    Box(Modifier.fillMaxWidth().height(IntrinsicSize.Min)) {
        // Under the row: the leading action on the left, the trailing pair on the right.
        Row(Modifier.matchParentSize()) {
            if (offset > 0f) {
                SwipeButton(primaryTitle, c.accentPrimary, c.onAccent, Modifier.width(with(density) { offset.toDp() }), "inboxSwipePrimary${item.id}") { close(onPrimary) }
            }
            Spacer(Modifier.weight(1f))
            if (offset < 0f) {
                val w = with(density) { (-offset / 2f).toDp() }
                SwipeButton("Snooze", Color(0xFF8E8E93), Color.White, Modifier.width(w), "inboxSnooze${item.id}") { close(onSnooze) }
                SwipeButton("Dismiss", AllternitStatic.StatusError, Color.White, Modifier.width(w), "inboxDismiss${item.id}") { close(onDismissItem) }
            }
        }
        InboxRow(
            item = item,
            store = store,
            focused = focused,
            onPrimary = onPrimary,
            onDeny = onDeny,
            onDone = onDone,
            onLater = onLater,
            onWhoApproves = onWhoApproves,
            modifier = Modifier
                .offset { IntOffset(offset.roundToInt(), 0) }
                .anchoredDraggable(state = state, orientation = Orientation.Horizontal, enabled = true, flingBehavior = fling),
        )
    }
}

@Composable
private fun SwipeButton(title: String, background: Color, ink: Color, modifier: Modifier, testTag: String, onClick: () -> Unit) {
    Box(
        modifier
            .fillMaxHeight()
            .background(background)
            .testTag(testTag)
            .clickable(role = Role.Button, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Text(title, color = ink, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Clip)
    }
}

/** [Closed]: decided before, or it may have gone out; the sheet shows the computer's message. */
private enum class HoldPhase { Loading, Shown, Failed, Approved, Denied, Changed, Expired, Closed }

private fun holdPhase(state: String?): HoldPhase? = when (state) {
    "approved" -> HoldPhase.Approved
    "denied" -> HoldPhase.Denied
    "changed" -> HoldPhase.Changed
    "expired", "gone" -> HoldPhase.Expired
    else -> null
}

/**
 * The phone approval Review pane as a sheet over the inbox (iOS PhoneHoldReviewSheet +
 * PhoneHoldReviewView, Option B): the large screen image, the details, then Deny / Approve.
 * Approve turns on only after the image has loaded; Deny always works. States: loading, shown,
 * failed, approved, denied, changed, expired. A 409 on Approve re-reads the hold.
 */
@Composable
private fun PhoneHoldReviewSheet(item: InboxItem, store: InboxStore, onClose: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var phase by remember(item.id) { mutableStateOf(HoldPhase.Loading) }
    var image by remember(item.id) { mutableStateOf<androidx.compose.ui.graphics.ImageBitmap?>(null) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val phone = item.phone
    val phoneName = phone?.phoneName?.trim()?.takeIf { it.isNotEmpty() } ?: "your phone"
    val actionLabel = phone?.element?.trim()?.takeIf { it.isNotEmpty() }
        ?: phone?.intent?.trim()?.takeIf { it.isNotEmpty() } ?: phone?.tool ?: "this step"

    suspend fun loadCrop(keepPhase: Boolean = false) {
        if (!keepPhase) phase = HoldPhase.Loading
        val loaded = store.crop(item.holdId)?.asImageBitmap()
        image = loaded
        if (!keepPhase) phase = if (loaded == null) HoldPhase.Failed else HoldPhase.Shown
    }

    LaunchedEffect(item.id) {
        val done = holdPhase(store.holdState(item.holdId))
        if (done != null) {
            phase = done
            if (done == HoldPhase.Changed) loadCrop(keepPhase = true)
        } else {
            loadCrop()
        }
    }

    fun decide(approve: Boolean) {
        if (busy) return
        busy = true
        error = null
        scope.launch {
            when (val r = store.decideReviewed(item, approve)) {
                InboxStore.Decision.Done -> phase = if (approve) HoldPhase.Approved else HoldPhase.Denied
                is InboxStore.Decision.Conflict -> phase = holdPhase(store.holdState(item.holdId)) ?: HoldPhase.Changed
                InboxStore.Decision.Gone -> phase = holdPhase(store.holdState(item.holdId)) ?: HoldPhase.Expired
                is InboxStore.Decision.Closed -> { error = r.message; phase = HoldPhase.Closed }
                is InboxStore.Decision.Failed -> error = r.message
            }
            busy = false
        }
    }

    ShellSheet(
        title = "Review",
        onDismiss = onClose,
        testTag = "inboxReview",
        trailing = SheetAction("Done", onClose, bold = true, testTag = "inboxReviewDone"),
    ) {
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text("APPROVAL · PHONE", color = c.textSecondary, fontSize = 11.sp, fontWeight = FontWeight.SemiBold)
                Text(item.summary, color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
                Text(listOfNotNull(phoneName, phone?.app?.takeIf { it.isNotBlank() }).joinToString(" · "), color = c.textSecondary, fontSize = 12.sp)
            }
            Box(
                Modifier
                    .fillMaxWidth()
                    .height(380.dp)
                    .clip(RoundedCornerShape(16.dp))
                    .background(c.fillNeutral)
                    .border(1.dp, c.borderSubtle, RoundedCornerShape(16.dp)),
                contentAlignment = Alignment.Center,
            ) {
                when (phase) {
                    HoldPhase.Loading -> Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        CircularProgressIndicator(Modifier.size(22.dp), strokeWidth = 2.dp, color = c.textSecondary)
                        Text("Loading the phone's screen…", color = c.textSecondary, fontSize = 13.sp)
                    }
                    HoldPhase.Failed -> Column(
                        Modifier.padding(horizontal = 24.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Icon(painterResource(com.allternit.core.design.R.drawable.ph_image), contentDescription = null, tint = c.textSecondary, modifier = Modifier.size(26.dp))
                        Text("Could not load the screen. Approve stays off until you can see it.", color = c.textPrimary, fontSize = 13.sp, textAlign = TextAlign.Center)
                        InboxButton("Try again", prominent = false, enabled = true, testTag = "inboxReviewRetry") { scope.launch { loadCrop() } }
                    }
                    else -> image?.let {
                        androidx.compose.foundation.Image(
                            bitmap = it,
                            contentDescription = "Screenshot of $phoneName at this step",
                            contentScale = androidx.compose.ui.layout.ContentScale.Fit,
                            modifier = Modifier.fillMaxSize().padding(8.dp).clip(RoundedCornerShape(10.dp)),
                        )
                    }
                }
            }
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                phone?.goal?.takeIf { it.isNotBlank() }?.let { HoldDetail("Goal", it) }
                val review = item.review?.review
                if (review != null) SendReviewBody(review)
                else {
                    phone?.to?.takeIf { it.isNotBlank() }?.let { HoldDetail("To", it) }
                    phone?.text?.takeIf { it.isNotBlank() }?.let { HoldDetail("Message", it) }
                }
                HoldDetail("Action", actionLabel)
            }
            when (phase) {
                HoldPhase.Approved -> HoldOutcome(DesignR.drawable.ph_check_circle_fill, AllternitStatic.StatusSuccess, "Approved. Your bot taps \"$actionLabel\" now.")
                HoldPhase.Denied -> HoldOutcome(DesignR.drawable.ph_x, AllternitStatic.StatusError, "Denied. The task stopped and nothing was done on your phone.")
                HoldPhase.Expired -> HoldOutcome(com.allternit.core.design.R.drawable.ph_clock, c.textSecondary, "Expired. Nobody answered in 5 minutes, so the task ended and nothing was done.")
                HoldPhase.Closed -> HoldOutcome(DesignR.drawable.ph_warning, AllternitStatic.StatusWarning, error.orEmpty())
                HoldPhase.Changed -> {
                    HoldOutcome(DesignR.drawable.ph_arrows_down_up, AllternitStatic.StatusWarning, "Changed. The screen moved since your bot asked. Check the new screen, then decide.")
                    HoldButtons(approveEnabled = false, busy = busy, onDeny = { decide(false) }, onApprove = { decide(true) })
                }
                else -> Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (phase != HoldPhase.Shown) Text("Approve turns on when the screen has loaded.", color = c.textSecondary, fontSize = 13.sp)
                    error?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 13.sp) }
                    HoldButtons(approveEnabled = phase == HoldPhase.Shown, busy = busy, onDeny = { decide(false) }, onApprove = { decide(true) })
                }
            }
        }
    }
}

/**
 * The whole message before it goes out (docs/contracts/CONTRACT-need-you.md sections 2 and 3; iOS SendReviewSheet):
 * every recipient, the full text and each file name. Approve sends `surface: "android_sheet"` with the hash of what is
 * on screen; a message that changed is loaded again to be read again, never approved again by itself. With no whole
 * message on file only Deny is offered.
 */
@Composable
private fun SendReviewSheet(item: InboxItem, store: InboxStore, onClose: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var shown by remember(item.id) { mutableStateOf(item) }
    /** How it ended; null while it waits. */
    var outcome by remember(item.id) { mutableStateOf<HoldPhase?>(null) }
    var busy by remember { mutableStateOf(false) }
    var notice by remember { mutableStateOf<String?>(null) }
    val review = shown.review?.review
    val isSend = review != null
    val reviewKind = (review?.get("kind") as? JsonPrimitive)?.contentOrNull
    val canApprove = shown.canApprove && !shown.isDenyOnly && !shown.isMailSend
    val uriHandler = androidx.compose.ui.platform.LocalUriHandler.current

    /** The computer refused: show what is waiting now, to be read again. */
    suspend fun reload(why: String) {
        store.refresh()
        val answer = store.stillWaiting(item.id)
        val fresh = answer.getOrNull()
        when {
            fresh != null -> { shown = fresh; notice = why }
            answer.isSuccess -> outcome = HoldPhase.Changed
            else -> notice = "This changed, and the new version didn't load. Close this and open it again."
        }
    }

    fun decide(approve: Boolean) {
        if (busy || (approve && !canApprove)) return
        busy = true
        notice = null
        scope.launch {
            if (!approve && shown.isPeerHeld) {
                store.dismiss(shown)
                if (store.failures[shown.id] == null) outcome = HoldPhase.Denied else notice = store.failures[shown.id]
            } else when (val r = store.decideReviewed(shown, approve)) {
                InboxStore.Decision.Done -> outcome = if (approve) HoldPhase.Approved else HoldPhase.Denied
                InboxStore.Decision.Gone -> outcome = HoldPhase.Changed
                is InboxStore.Decision.Closed -> { notice = r.message; outcome = HoldPhase.Closed }
                is InboxStore.Decision.Conflict -> {
                    val code = r.code.orEmpty().lowercase()
                    when {
                        "expired" in code -> { outcome = HoldPhase.Expired; store.removeLocally(shown.id) }
                        "full_text_missing" in code -> reload("The whole message isn't on file, so it can't be sent. Deny it and ask the bot to send it again.")
                        "review_required" in code -> reload("Nothing was approved. Read all of it below, then approve it.")
                        else -> reload("This changed, so nothing was approved. Read it again below.")
                    }
                }
                is InboxStore.Decision.Failed -> notice = r.message
            }
            busy = false
        }
    }

    ShellSheet(
        title = when (reviewKind) { "email" -> "Review email"; "text" -> "Review text"; "call" -> "Review call"; else -> "Review" },
        onDismiss = onClose,
        testTag = "inboxReview",
        trailing = SheetAction("Done", onClose, bold = true, testTag = "inboxReviewDone"),
    ) {
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Text(if (shown.botName.isBlank()) "Waiting for your OK" else "${shown.botName} is waiting for your OK", color = c.textSecondary, fontSize = 13.sp)
            if (shown.isMailSend) {
                Text(shown.summary, color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
                Text("This app can't show the mail yet. Open this request in Allternit on the web or your computer to read and approve it.", color = c.textSecondary, fontSize = 15.sp)
                InboxButton("Open on the web", prominent = false, enabled = true, testTag = "inboxReviewWeb") { runCatching { uriHandler.openUri("https://ai.allternit.com/?allternit_inbox=" + URLEncoder.encode(shown.id, "UTF-8")) } }
            } else if (review != null && !shown.isDenyOnly) SendReviewBody(review)
            else {
                Text(shown.summary, color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
                if (shown.isDenyOnly) Text(shown.denyOnlyReason, color = c.textSecondary, fontSize = 15.sp)
                else (shown.fullText ?: shown.text)?.takeIf { it.isNotBlank() && it != shown.summary }?.let { Text(it, color = c.textPrimary, fontSize = 14.sp) }
            }
            when (outcome) {
                HoldPhase.Approved -> HoldOutcome(DesignR.drawable.ph_check_circle_fill, AllternitStatic.StatusSuccess, if (isSend && reviewKind != "call") "Approved. It is being sent." else "Approved.")
                HoldPhase.Denied -> HoldOutcome(DesignR.drawable.ph_x, AllternitStatic.StatusError, if (isSend || shown.isDenyOnly || shown.isMailSend) "Denied. Nothing was sent." else "Denied.")
                HoldPhase.Expired -> HoldOutcome(DesignR.drawable.ph_clock, c.textSecondary, "This ran out of time. Nothing was sent.")
                HoldPhase.Closed -> HoldOutcome(DesignR.drawable.ph_warning, AllternitStatic.StatusWarning, notice.orEmpty())
                null -> Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    notice?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 13.sp) }
                    if (canApprove) HoldButtons(
                        approveEnabled = true, busy = busy, onDeny = { decide(false) }, onApprove = { decide(true) },
                        denyTitle = if (shown.isPeerHeld) "Refuse" else if (shown.kind == "suggestion") "Not now" else if (shown.kind == "email_draft") "Don't send" else "Deny",
                        approveTitle = when {
                            reviewKind == "call" -> "Approve call"
                            isSend -> "Approve and send"
                            shown.primaryLabel.isBlank() || shown.primaryLabel == "Review" -> "Approve"
                            else -> shown.primaryLabel
                        },
                    ) else InboxButton(if (shown.isMailSend) "Decline" else "Deny", prominent = false, enabled = !busy, testTag = "inboxReviewDeny") { decide(false) }
                }
                else -> HoldOutcome(DesignR.drawable.ph_check_circle_fill, c.textSecondary, "Already handled")
            }
        }
    }
}

@Composable
internal fun HoldDetail(title: String, value: String) {
    val c = AllternitTheme.colors
    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(title, color = c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.Medium, modifier = Modifier.width(64.dp))
        Text(value, color = c.textPrimary, fontSize = 13.sp)
    }
}

@Composable
internal fun HoldOutcome(icon: Int, tint: Color, text: String) {
    val c = AllternitTheme.colors
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).padding(12.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(painterResource(icon), contentDescription = null, tint = tint, modifier = Modifier.size(18.dp))
        Text(text, color = c.textPrimary, fontSize = 15.sp)
    }
}

/** Deny (outlined) and Approve (ink on paper in both themes, iOS). */
@Composable
private fun HoldButtons(approveEnabled: Boolean, busy: Boolean, onDeny: () -> Unit, onApprove: () -> Unit, denyTitle: String = "Deny", approveTitle: String = "Approve") {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(12.dp)
    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Box(
            Modifier.weight(1f).heightIn(min = 44.dp).clip(shape).background(c.fillNeutral).border(1.dp, c.borderSubtle, shape)
                .testTag("inboxReviewDeny").clickable(enabled = !busy, role = Role.Button, onClick = onDeny),
            contentAlignment = Alignment.Center,
        ) { Text(denyTitle, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold) }
        Box(
            Modifier.weight(1f).heightIn(min = 44.dp).clip(shape).background(c.textPrimary.copy(alpha = if (approveEnabled) 1f else 0.28f))
                .testTag("inboxReviewApprove").clickable(enabled = approveEnabled && !busy, role = Role.Button, onClick = onApprove)
                .semantics { if (!approveEnabled) stateDescription = "Turns on when the screen has loaded" },
            contentAlignment = Alignment.Center,
        ) { Text(if (busy) "Working…" else approveTitle, color = c.bgPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold) }
    }
}

/** cloud-api's account-state refusals (428 "No data-plane node", compute_required, free_computers_retired): no computer, not a timeout. */
private fun isComputeGateText(message: String?): Boolean =
    message != null && (Regex("""\b428\b""").containsMatchIn(message) || com.allternit.core.api.NoComputerRule.isGate(null, null, message) || Regex("""\b(compute_required|free_computers_retired)\b""", RegexOption.IGNORE_CASE).containsMatchIn(message))
