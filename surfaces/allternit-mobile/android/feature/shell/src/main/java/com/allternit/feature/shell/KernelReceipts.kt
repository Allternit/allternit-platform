package com.allternit.feature.shell

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiCall
import com.allternit.core.api.ApiConfig
import com.allternit.core.api.ApiResult
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.FriendlyErrorMessage
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.longOrNull
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrl

// Shell IA D2-16f (iOS twin D2-16e): the "Done" record under Needs you, from the cloud kernel receipt chain
// (cloud-api routes/kernel_receipts.rs, platform PR #3802 / D2-16k). Read-only. Nothing here is invented: a row
// with no `action` gets a plain line from its kind and decision.

/** One receipt row, as `GET /api/v1/kernel/relay/receipts` returns it. */
internal data class KernelReceipt(
    val receiptId: String,
    val idx: Long,
    val kind: String,
    val decision: String,
    /** The action the payload names, or null (relay hops and cloud resolves carry only a request id). */
    val action: String?,
    /** `payload.request_id`, when the row is about one approval request: how the strip matches the answer you just gave. */
    val requestId: String?,
    /** Epoch millis from `created_at`; null when it cannot be read. */
    val createdMs: Long?,
) {
    /** The action, or a plain line from kind and decision (never invented detail). */
    val line: String
        get() = action ?: when (kind) {
            "relay_forwarded", "relay_result" -> "Approval resolved"
            "relay_received" -> "Approval request received"
            "relay_refused" -> "Approval refused"
            else -> "Recorded: " + kind.replace("_", " ").replace("-", " ")
        }

    /** "Approve", "Deny", "Forbidden caller": the decision in plain words; null when empty. */
    val decisionLabel: String?
        get() = decision.takeIf { it.isNotEmpty() }?.let { it.replace("_", " ").replaceFirstChar { c -> c.uppercase() } }

    companion object {
        fun from(o: JsonObject): KernelReceipt? {
            val id = o.str("receipt_id")?.takeIf { it.isNotEmpty() } ?: return null
            val idx = (o["idx"] as? JsonPrimitive)?.longOrNull ?: return null
            val payload = o["payload"] as? JsonObject
            return KernelReceipt(
                receiptId = id,
                idx = idx,
                kind = o.str("kind") ?: "",
                decision = o.str("decision") ?: "",
                action = o.str("action")?.takeIf { it.isNotBlank() },
                requestId = payload?.str("request_id"),
                createdMs = o.str("created_at")?.let { KernelApproval.deadlineMillis(JsonPrimitive(it)) },
            )
        }
    }
}

private fun JsonObject.str(key: String): String? = (this[key] as? JsonPrimitive)?.takeIf { it.isString }?.contentOrNull

/** One page of receipts, newest first; [nextBefore] is the idx to pass as `before` for the next page, null at the end. */
internal data class KernelReceiptPage(val receipts: List<KernelReceipt>, val nextBefore: Long?)

/** The answer to "Check the record": all rows hash-linked, or the first bad one. */
internal sealed interface KernelVerify {
    data class Clean(val rows: Long) : KernelVerify
    data class Broken(val idx: Long?, val reason: String?) : KernelVerify
    data class Failed(val message: String) : KernelVerify
}

/** What the Inbox "Done" section is showing. */
internal sealed interface ReceiptsLoad {
    data object Idle : ReceiptsLoad
    data object Loading : ReceiptsLoad
    data class Failed(val message: String) : ReceiptsLoad
}

/** Cloud-api calls for the receipt chain, with the signed-in session only (same pattern as [KernelApprovalClient]). */
internal object KernelReceiptClient {
    const val PAGE = 50

    private fun base(): HttpUrl = ApiConfig().cloudBaseUrl.toString().trimEnd('/').toHttpUrl()

    /** Plain words for a failed call: person_required, kernel_unavailable, then the status, then a friendly network line. */
    private fun failure(r: ApiResult<*>): String = when (r) {
        is ApiResult.HttpError -> when {
            r.code == "person_required" -> "The record is kept for your own signed-in account."
            r.code == "kernel_unavailable" || r.status == 503 -> "The record can't be reached right now. Try again in a moment."
            r.status == 401 -> "Sign in to see the record."
            else -> statusSentence(r.status) ?: "That didn't load. Try again."
        }
        is ApiResult.Network -> FriendlyErrorMessage.from(r.cause.message ?: "", "load the record")
        else -> "That didn't load. Try again."
    }

    /** `GET /api/v1/kernel/relay/receipts?limit=&before=`. */
    suspend fun list(before: Long? = null, limit: Int = PAGE): Result<KernelReceiptPage> {
        val url = base().newBuilder().addPathSegments("api/v1/kernel/relay/receipts")
            .addQueryParameter("limit", limit.toString()).apply { before?.let { addQueryParameter("before", it.toString()) } }.build()
        return when (val r = ApiCall.execute(ShellApi.okHttp, com.allternit.core.api.ApiJson.default, ApiCall.request("GET", url, null), JsonElement.serializer())) {
            is ApiResult.Ok -> {
                val body = (r.value as? JsonObject)?.get("body") as? JsonObject
                val rows = (body?.get("receipts") as? JsonArray).orEmpty().mapNotNull { (it as? JsonObject)?.let(KernelReceipt::from) }
                val next = (body?.get("next_before") as? JsonPrimitive)?.takeIf { it !is JsonNull }?.longOrNull
                Result.success(KernelReceiptPage(rows, next))
            }
            else -> Result.failure(IllegalStateException(failure(r)))
        }
    }

    /** `GET /api/v1/kernel/relay/receipts/verify`: on demand only, never with the list. */
    suspend fun verify(): KernelVerify =
        when (val r = ApiCall.execute(ShellApi.okHttp, com.allternit.core.api.ApiJson.default, ApiCall.request("GET", base().newBuilder().addPathSegments("api/v1/kernel/relay/receipts/verify").build(), null), JsonElement.serializer())) {
            is ApiResult.Ok -> {
                val body = (r.value as? JsonObject)?.get("body") as? JsonObject
                val ok = (body?.get("ok") as? JsonPrimitive)?.booleanOrNull
                val bad = body?.get("first_bad") as? JsonObject
                when {
                    ok == null -> KernelVerify.Failed("That didn't load. Try again.")
                    ok && bad == null -> KernelVerify.Clean((body?.get("rows") as? JsonPrimitive)?.longOrNull ?: 0L)
                    else -> KernelVerify.Broken((bad?.get("idx") as? JsonPrimitive)?.longOrNull, bad?.str("reason"))
                }
            }
            else -> KernelVerify.Failed(failure(r))
        }
}

/** A receipt for an approval you just answered, shown briefly on the Island strip (only when the list returned a row for it). */
internal data class ReceiptNotice(val receiptId: String, val line: String, val decision: String?)

internal object KernelReceiptText {
    /** "just now", "5 min ago", "3 hr ago", "2 d ago"; empty when the time is unknown. */
    fun ago(ms: Long?, nowMs: Long = System.currentTimeMillis()): String {
        if (ms == null) return ""
        val s = ((nowMs - ms) / 1000).coerceAtLeast(0)
        return when {
            s < 60 -> "just now"
            s < 3600 -> "${s / 60} min ago"
            s < 86_400 -> "${s / 3600} hr ago"
            else -> "${s / 86_400} d ago"
        }
    }

    fun verifyLine(v: KernelVerify): String = when (v) {
        is KernelVerify.Clean -> "Record checked: all ${v.rows} items are intact."
        is KernelVerify.Broken -> "Record problem" + (v.idx?.let { " at item $it" } ?: "") + (v.reason?.let { ": " + it.replace("_", " ") } ?: "") + "."
        is KernelVerify.Failed -> v.message
    }
}

/** The newest receipt whose payload names this approval request, or null (the strip then shows nothing). */
internal fun receiptFor(page: KernelReceiptPage, requestId: String): ReceiptNotice? =
    page.receipts.firstOrNull { it.requestId == requestId }?.let { ReceiptNotice(it.receiptId, it.line, it.decisionLabel) }

/**
 * The "Done" section under the Needs-you rows: newest receipts, "Show older" while the page has [nextBefore], an empty
 * state, a load failure line, and "Check the record" with its answer.
 */
internal fun LazyListScope.doneSection(
    receipts: List<KernelReceipt>,
    loaded: Boolean,
    load: ReceiptsLoad,
    nextBefore: Long?,
    verify: KernelVerify?,
    verifying: Boolean,
    onMore: () -> Unit,
    onVerify: () -> Unit,
) {
    item(key = "doneHead") { DoneHeader() }
    if (receipts.isEmpty()) {
        item(key = "doneEmpty") {
            val c = AllternitTheme.colors
            val text = when {
                load is ReceiptsLoad.Failed -> load.message
                !loaded -> "Loading the record…"
                else -> "Nothing recorded yet. Answers you give will show up here."
            }
            Text(text, color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 8.dp).testTag("doneEmpty"))
        }
    }
    items(receipts, key = { "receipt:" + it.receiptId }) { r ->
        ReceiptRow(r)
        HorizontalDivider(color = AllternitTheme.colors.borderSubtle, modifier = Modifier.padding(start = 20.dp))
    }
    if (receipts.isNotEmpty() && load is ReceiptsLoad.Failed) item(key = "doneFailed") {
        Text(load.message, color = AllternitStatic.StatusError, fontSize = 13.sp, modifier = Modifier.padding(horizontal = 20.dp, vertical = 8.dp))
    }
    if (nextBefore != null) item(key = "doneMore") {
        Row(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 8.dp)) {
            InboxButton(title = if (load is ReceiptsLoad.Loading) "Loading…" else "Show older", prominent = false, enabled = load !is ReceiptsLoad.Loading, testTag = "doneMore", onClick = onMore)
        }
    }
    item(key = "doneVerify") {
        val c = AllternitTheme.colors
        Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row { InboxButton(title = if (verifying) "Checking…" else "Check the record", prominent = false, enabled = !verifying, testTag = "doneVerify", onClick = onVerify) }
            verify?.let {
                val bad = it !is KernelVerify.Clean
                Text(
                    KernelReceiptText.verifyLine(it),
                    color = if (bad) AllternitStatic.StatusError else c.textSecondary, fontSize = 13.sp,
                    modifier = Modifier.testTag("doneVerifyResult").semantics { contentDescription = KernelReceiptText.verifyLine(it) },
                )
            }
        }
    }
}

@Composable
private fun DoneHeader() {
    val c = AllternitTheme.colors
    Text("DONE", color = c.textSecondary, fontSize = 11.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.fillMaxWidth().padding(start = 20.dp, end = 20.dp, top = 16.dp, bottom = 4.dp))
}

@Composable
private fun ReceiptRow(r: KernelReceipt) {
    val c = AllternitTheme.colors
    Column(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 10.dp).testTag("receipt${r.receiptId}"), verticalArrangement = Arrangement.spacedBy(3.dp)) {
        Text(r.line, color = c.textPrimary, fontSize = 15.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
        Text(listOfNotNull(r.decisionLabel, KernelReceiptText.ago(r.createdMs).takeIf { it.isNotEmpty() }).joinToString(" · "), color = c.textSecondary, fontSize = 12.sp)
    }
}
