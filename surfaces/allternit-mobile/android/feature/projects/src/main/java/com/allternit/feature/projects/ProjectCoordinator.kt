package com.allternit.feature.projects

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import android.util.Base64
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.widthIn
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
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiResult
import com.allternit.core.design.EmptyArtKind
import com.allternit.core.design.EmptyBox
import com.allternit.core.design.ErrorRetry
import com.allternit.core.design.SectionLabel
import com.allternit.core.design.SkeletonRows
import com.allternit.core.design.SlidingSegmented
import com.allternit.core.design.FriendlyStyle
import com.allternit.core.design.FriendlyState
import com.allternit.core.design.InlineEmpty
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.ApproveOutcome
import com.allternit.feature.artifacts.ThreadApprovalClient
import com.allternit.feature.artifacts.LibraryField
import com.allternit.feature.artifacts.LibraryHeader
import com.allternit.feature.artifacts.LibraryIconButton
import com.allternit.feature.artifacts.LibraryNet
import com.allternit.feature.artifacts.LibraryRowButton
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.artifacts.LibrarySpinner
import com.allternit.feature.artifacts.bool
import com.allternit.feature.artifacts.child
import com.allternit.feature.artifacts.friendly
import com.allternit.feature.artifacts.list
import com.allternit.feature.artifacts.listUnder
import com.allternit.feature.artifacts.num
import com.allternit.feature.artifacts.obj
import com.allternit.feature.artifacts.parseTime
import com.allternit.feature.artifacts.str
import java.text.SimpleDateFormat
import java.util.Locale
import kotlinx.coroutines.Dispatchers
import com.allternit.core.api.launchDeleteBound as launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonObject

/*
 * The parts of iOS ProjectDetailView that talk to the project coordinator (BotProjectClient):
 * registration (`PUT project-workspaces/chat-<id>`), the conversation (`projects/<id>/messages`),
 * the status record, the project's server threads, Delegate (`projects/<id>/delegate`), project
 * memory (`memory/v2`), Add files (`POST uploads` + `cowork/projects/<id>/files`) and the folder
 * picker over the computer's folders (`v1/path`, `v1/file/tree` through the runtime relay).
 */

/** A GET on the user's computer through the runtime relay (the shell's ChatBackend.runtimeJson). */
typealias RuntimeGet = suspend (path: String) -> Result<JsonElement>

data class ProjectMessage(val id: String, val role: String, val text: String, val kind: String?, val threadCount: Int, val threadRows: List<ReceiptThread>, val at: Long,
    /** The same message decoded with the Al kinds (greeting, working, action, watch, synthesis refs); null when it did not decode. */
    val gap: ProjectGapMessage? = null)
/** A thread chip under Al's reply. [existing] / [reopened] mark a follow-up; older servers send neither. */
data class ReceiptThread(val id: String?, val title: String, val existing: Boolean = false, val reopened: Boolean = false) {
    val label: String? get() = if (reopened) "Reopened" else if (existing) "Follow-up" else null
}

/** The line under the user's message for a fanout of [total] threads, [existing] of which already existed. */
internal fun fanoutReceipt(total: Int, existing: Int): String {
    val started = total - existing
    val sent = if (existing == 0) started else existing
    val line = if (sent == 1) "Sent to 1 thread" else "Sent to $sent threads"
    return if (existing > 0 && started > 0) "$line · started $started" else line
}

data class ProjectThread(val id: String, val title: String, val group: String, val statusLine: String?, val sessionId: String?, val at: Long,
    val resultRevision: Int = 0, val approvedRevision: Int? = null, val needsApproval: Boolean = false,
    val dependsOn: List<String> = emptyList(), val dependencyConditions: Map<String, String> = emptyMap(),
    val workerKind: String? = null, val resultKind: String? = null,
    val createdAt: Long = 0, val question: String? = null,
) {
    /** Waiting on you: the thread asks, or its result needs approval. */
    val waitingOnYou get() = group == "waiting" || needsApproval
    val approvalDependencyIds get() = dependsOn.filter { dependencyConditions[it] == "approval" }
}

/** Title of the first thread [t] waits on through an approval edge that still needs approval. */
internal fun blockedOnApprovalTitle(t: ProjectThread, all: List<ProjectThread>): String? =
    t.approvalDependencyIds.firstNotNullOfOrNull { id -> all.firstOrNull { it.id == id && it.needsApproval }?.title }

object CoordinatorClient {
    private fun esc(s: String) = LibraryNet.escape(s)

    /** The coordinator's id if it is registered already (no write). */
    suspend fun existing(p: LibraryProject): String? =
        if (p.workspaceRowId != null || p.mode == ProjectMode.Bot) p.canonicalProjectId else (ProjectRuntime.get("project-workspaces/${esc("chat-${p.nativeId}")}") as? ApiResult.Ok)?.value.obj.str("projectId")

    /** iOS ensureCoordinator: the coordinator's id (`projectId` of the chat workspace), registering it on first use. */
    suspend fun ensure(p: LibraryProject, directory: String?): String? {
        if (p.workspaceRowId != null || p.mode == ProjectMode.Bot) return p.canonicalProjectId
        val key = "project-workspaces/${esc("chat-${p.nativeId}")}"
        (ProjectRuntime.get(key) as? ApiResult.Ok)?.value.obj.str("projectId")?.let { return it }
        val r = ProjectRuntime.send("PUT", key, buildJsonObject {
            put("nativeId", p.nativeId); put("mode", "chat"); put("title", p.title)
            if (p.description == null) put("description", JsonNull) else put("description", p.description)
            putJsonObject("settings") { put("context", p.description ?: ""); if (directory == null) put("directory", JsonNull) else put("directory", directory) }
        })
        return (r as? ApiResult.Ok)?.value.obj.str("projectId")
    }

    /** iOS setWorkspaceDirectory: merge `settings.directory` into the stored workspace and PUT it back. */
    suspend fun setDirectory(p: LibraryProject, directory: String?): Boolean {
        val key = "project-workspaces/${esc("chat-${p.nativeId}")}"
        val current = (ProjectRuntime.get(key) as? ApiResult.Ok)?.value.obj ?: return false
        val settings = current.child("settings") ?: JsonObject(emptyMap())
        val next = if (directory == null) JsonObject(settings - "directory") else JsonObject(settings + ("directory" to JsonPrimitive(directory)))
        return ProjectRuntime.send("PUT", key, buildJsonObject {
            put("nativeId", p.nativeId); put("mode", "chat"); put("title", p.title)
            if (p.description == null) put("description", JsonNull) else put("description", p.description)
            put("settings", next)
        }) is ApiResult.Ok
    }

    suspend fun messages(id: String): List<ProjectMessage>? =
        (ProjectRuntime.get("projects/${esc(id)}/messages") as? ApiResult.Ok)?.value.listUnder("messages").mapNotNull { o ->
            val mid = o.str("id") ?: return@mapNotNull null
            val payload = o.child("payload")
            val threads = payload.list("threads")
            ProjectMessage(
                mid, o.str("role") ?: "coordinator", o.str("text") ?: "", payload.str("kind"),
                threads.size.takeIf { it > 0 } ?: payload.num("threads")?.toInt() ?: 0,
                threads.mapNotNull { t -> t.str("title")?.let { ReceiptThread(t.str("id"), it, t.bool("existing") == true, t.bool("reopened") == true) } } +
                    listOfNotNull(payload.str("threadTitle")?.let { ReceiptThread(payload.str("threadId"), it, reopened = payload.str("kind") == "routed" && payload.bool("reopened") == true) }),
                parseTime(o.str("createdAt") ?: o.str("created_at")),
                gap = ProjectGapMessage.from(o),
            )
        }

    /** Files per message: mirrors MAX_MESSAGE_ATTACHMENTS in cmd/allternit-api gizzi_chat_stream.rs (the server drops the rest). */
    const val MAX_FILES = 10

    /**
     * Uploads [files] (`POST uploads`, as attachProjectFile does) and posts the message with them as `attachments`.
     * False when any upload or the post fails; nothing is sent then, so the caller keeps the text and the files.
     * With no files the send is batched (202): Al may still be working on an earlier message, so the caller keeps
     * its composer open. A batch carries text only, so a send with files posts on its own.
     */
    suspend fun send(context: Context, id: String, text: String, files: List<Uri> = emptyList()): Boolean {
        if (files.isEmpty()) return try { ProjectGapsClient.sendBatched(id, text); true } catch (_: ProjectsGapError) { false }
        val refs = files.take(MAX_FILES).map { uri -> uploadRef(context, uri) ?: return false }
        return ProjectRuntime.send("POST", "projects/${esc(id)}/messages", buildJsonObject {
            put("text", text); put("workdir", JsonNull)
            if (refs.isNotEmpty()) put("attachments", kotlinx.serialization.json.JsonArray(refs))
        }) is ApiResult.Ok
    }

    private suspend fun uploadRef(context: Context, uri: Uri): kotlinx.serialization.json.JsonObject? = withContext(Dispatchers.IO) {
        val resolver = context.contentResolver
        val name = fileName(context, uri)
        val mime = resolver.getType(uri) ?: "application/octet-stream"
        val bytes = runCatching { resolver.openInputStream(uri)?.use { it.readBytes() } }.getOrNull() ?: return@withContext null
        val up = ProjectRuntime.send("POST", "uploads", buildJsonObject { put("name", name); put("mediaType", mime); put("dataBase64", Base64.encodeToString(bytes, Base64.NO_WRAP)) })
        val url = (up as? ApiResult.Ok)?.value.obj.str("url") ?: return@withContext null
        buildJsonObject { put("url", url); put("mediaType", mime); put("name", name) }
    }

    fun fileName(context: Context, uri: Uri): String =
        context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) it.getString(0) else null } ?: "file"

    /** A user message on a thread's chat session: the bots feature's `sendUserMessage` (`POST agent-sessions/<id>/messages`). */
    suspend fun sendToThread(sessionId: String, text: String): Boolean =
        ProjectRuntime.send("POST", "agent-sessions/${esc(sessionId)}/messages", buildJsonObject {
            put("text", text)
            putJsonObject("metadata") { put("time_zone", java.util.TimeZone.getDefault().id) }
        }) is ApiResult.Ok

    suspend fun status(id: String): ProjectStatus? =
        ProjectStatus.from((ProjectRuntime.get("cowork/projects/${esc(id)}/status") as? ApiResult.Ok)?.value.obj.child("status"))

    suspend fun threads(id: String): List<ProjectThread> =
        (ProjectRuntime.get("threads?projectId=${esc(id)}&includeResolved=true") as? ApiResult.Ok)?.value.listUnder("threads")
            .filter { it.bool("incognito") != true }
            .mapNotNull { o ->
                ProjectThread(
                    o.str("id") ?: return@mapNotNull null, o.str("title") ?: "Untitled", o.str("group") ?: "idle",
                    o.str("statusLine"), o.str("currentSessionId"), parseTime(o.str("lastActivityAt")),
                    resultRevision = o.num("resultRevision")?.toInt() ?: 0,
                    approvedRevision = o.num("approvedRevision")?.toInt(),
                    needsApproval = o.bool("needsApproval") == true,
                    createdAt = parseTime(o.str("createdAt") ?: o.str("created_at")),
                    question = o.str("question") ?: o.str("needsText"),
                    workerKind = o.str("workerKind"), resultKind = o.str("resultKind"),
                    dependsOn = (o["dependsOn"] as? kotlinx.serialization.json.JsonArray)?.mapNotNull { (it as? kotlinx.serialization.json.JsonPrimitive)?.contentOrNull }.orEmpty(),
                    dependencyConditions = (o["dependencyConditions"] as? kotlinx.serialization.json.JsonObject)
                        ?.mapNotNull { (k, v) -> (v as? kotlinx.serialization.json.JsonPrimitive)?.contentOrNull?.let { k to it } }?.toMap().orEmpty(),
                )
            }.orEmpty()

    /** iOS memoryFacts: facts whose source observation came from one of [sessionIds]. Silent on failure. */
    suspend fun memoryFacts(sessionIds: Set<String>): List<String> {
        if (sessionIds.isEmpty()) return emptyList()
        val obs = (ProjectRuntime.get("memory/v2/observations?limit=500") as? ApiResult.Ok)?.value.listUnder("observations")
            .filter { it.str("session_id") in sessionIds }.mapNotNull { it.str("id") }.toSet()
        if (obs.isEmpty()) return emptyList()
        return (ProjectRuntime.get("memory/v2/facts?limit=500") as? ApiResult.Ok)?.value.listUnder("facts")
            .filter { it.str("source_observation_id") in obs }.mapNotNull { it.str("fact") }
    }
}

// MARK: - Conversation (iOS ProjectConversationView)

private val timeFmt = SimpleDateFormat("h:mm a", Locale.getDefault())
private val dayFmt = SimpleDateFormat("MMM d", Locale.getDefault())

private fun dayLabel(t: Long): String {
    val day = 86_400_000L
    val today = System.currentTimeMillis() / day
    return when (t / day) { today -> "Today"; today - 1 -> "Yesterday"; else -> dayFmt.format(t) }
}

@Composable
fun ProjectConversation(
    messages: List<ProjectMessage>, threads: List<ProjectThread>,
    projectId: String? = null,
    /** `start_thread` | `add_repo` | `weekly_update` from the greeting. */
    onStarter: (String) -> Unit = {},
    onChanged: () -> Unit = {},
    onConnectGithub: () -> Unit = {},
    onOpenRoutines: () -> Unit = {},
    onOpenThread: (ProjectThread) -> Unit,
) {
    val c = AllternitTheme.colors
    Column(Modifier.fillMaxWidth().testTag("projectConversation"), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        var lastDay: String? = null
        messages.forEachIndexed { i, m ->
            val d = dayLabel(m.at)
            if (d != lastDay) {
                lastDay = d
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Box(Modifier.weight(1f).height(0.5.dp).background(c.borderSubtle))
                    Text(d, color = c.textTertiary, fontSize = 11.5.sp, modifier = Modifier.padding(horizontal = 8.dp))
                    Box(Modifier.weight(1f).height(0.5.dp).background(c.borderSubtle))
                }
            }
            if (m.role == "user") {
                Column(Modifier.fillMaxWidth().padding(start = 36.dp), horizontalAlignment = Alignment.End) {
                    Text(
                        m.text, color = c.textPrimary, fontSize = 13.5.sp,
                        modifier = Modifier.clip(RoundedCornerShape(topStart = 12.dp, topEnd = 12.dp, bottomStart = 12.dp, bottomEnd = 4.dp)).background(c.fillNeutral).padding(horizontal = 12.dp, vertical = 8.dp),
                    )
                    val next = messages.getOrNull(i + 1)
                    if (next != null && next.role != "user" && (next.kind == "fanout" || next.kind == "routed")) {
                        val sent = if (next.kind == "routed") "Sent to one thread" else fanoutReceipt(next.threadCount, next.threadRows.count { it.existing || it.reopened })
                        Text("↩ $sent ${timeFmt.format(m.at)}", color = c.textTertiary, fontSize = 11.5.sp)
                    }
                }
            } else if (alCard(m, projectId, threads, onStarter, onChanged, onConnectGithub, onOpenRoutines, onOpenThread)) {
                // An Al card replaced the plain row; day dividers above and waiting cards below are unchanged.
            } else {
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text("Al", color = c.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
                        Text(" · coordinator · ${timeFmt.format(m.at)}", color = c.textTertiary, fontSize = 12.sp)
                    }
                    if (m.kind == "synthesis") {
                        Text(m.text, color = c.textPrimary, fontSize = 13.5.sp, modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).border(1.dp, c.borderSubtle, RoundedCornerShape(12.dp)).padding(12.dp))
                    } else {
                        Text(m.text, color = if (m.kind == "blocked") AllternitStatic.StatusWarning else c.textPrimary, fontSize = 13.5.sp)
                    }
                    m.threadRows.forEach { r ->
                        ThreadChip(r.title, threads.firstOrNull { it.id == r.id } ?: threads.firstOrNull { it.title == r.title }, r.label, onOpenThread)
                    }
                }
            }
        }
        // A decision card for every thread that waits on you (iOS).
        threads.filter { it.waitingOnYou }.forEach { t ->
            Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(AllternitStatic.StatusWarning.copy(alpha = 0.12f)).padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Column(Modifier.fillMaxWidth().clickable { onOpenThread(t) }) {
                    Text("Needs you", color = AllternitStatic.StatusWarning, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
                    Text(t.title, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
                    t.statusLine?.let { Text(it, color = c.textSecondary, fontSize = 12.sp) }
                }
                if (t.needsApproval) {
                    com.allternit.feature.artifacts.ThreadApprovalBar(t.id, t.resultRevision, threads.count { t.id in it.approvalDependencyIds })
                }
            }
        }
        // A step blocked on an approval edge says what it waits for.
        threads.forEach { t ->
            blockedOnApprovalTitle(t, threads)?.let { Text("${t.title}: Waiting for approval of $it", color = c.textTertiary, fontSize = 12.sp) }
        }
    }
}

/** Draws the Al card for [m] when it has one; false means the plain row is used. */
@Composable
private fun alCard(
    m: ProjectMessage, projectId: String?, threads: List<ProjectThread>, onStarter: (String) -> Unit, onChanged: () -> Unit,
    onConnectGithub: () -> Unit, onOpenRoutines: () -> Unit, onOpenThread: (ProjectThread) -> Unit,
): Boolean {
    val g = m.gap ?: return false
    when (g.kind ?: m.kind) {
        "greeting" -> g.greeting?.let { AlGreetingCard(it, onStarter); return true }
        "working" -> g.working?.let { AlWorkingCard(it); return true }
        "action" -> if (projectId != null) g.action?.let { AlActionCard(projectId, it, onChanged, onConnectGithub, onOpenRoutines); return true }
        "watch" -> { AlWatchLine(g.text); return true }
        "synthesis" -> {
            val refs = g.gap.threadRefs.orEmpty()
            if (refs.isNotEmpty()) {
                AlThreadChips(refs, g.gap.readyForReview.orEmpty().toSet()) { id -> threads.firstOrNull { it.id == id }?.let(onOpenThread) }
                return true
            }
        }
    }
    return false
}

@Composable
private fun ThreadChip(title: String, thread: ProjectThread?, label: String?, onOpen: (ProjectThread) -> Unit) {
    val c = AllternitTheme.colors
    val dot = when (thread?.group) { "waiting" -> AllternitStatic.StatusWarning; "working" -> AllternitStatic.AccentChat; "resolved" -> AllternitStatic.StatusSuccess; else -> c.textTertiary }
    Row(
        Modifier.fillMaxWidth().heightIn(min = 44.dp).clip(RoundedCornerShape(12.dp)).border(1.dp, c.borderSubtle, RoundedCornerShape(12.dp))
            .clickable(enabled = thread != null) { thread?.let(onOpen) }.padding(horizontal = 12.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Box(Modifier.size(8.dp).clip(CircleShape).background(dot))
        Column(Modifier.weight(1f)) {
            Text(title, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
            thread?.statusLine?.let { Text(it, color = c.textSecondary, fontSize = 12.sp, maxLines = 1) }
        }
        label?.let { Text(it, color = c.textTertiary, fontSize = 11.5.sp, maxLines = 1) }
    }
}

/**
 * The coordinator composer (iOS ComposerView on the project page). A paperclip stages files shown as removable chips;
 * [onSend] gets the text and the files and returns whether the coordinator took them. The draft and the files are
 * cleared only after it did, so a failed upload or post keeps both.
 */
@Composable
fun CoordinatorComposer(
    sending: Boolean,
    runtimes: List<ProjectRuntimeOption> = emptyList(),
    /** A send with the sticky "To:" chip set: (runtime id, text). Runtimes take text only: the composer blocks send while files are attached. */
    onSendToRuntime: ((runtimeId: String, text: String) -> Unit)? = null,
    onSend: suspend (text: String, files: List<Uri>) -> Boolean,
) {
    val c = AllternitTheme.colors
    val context = androidx.compose.ui.platform.LocalContext.current
    val scope = rememberCoroutineScope()
    var text by remember { mutableStateOf("") }
    var files by remember { mutableStateOf<List<Uri>>(emptyList()) }
    var busy by remember { mutableStateOf(false) }
    var target by remember { mutableStateOf<ProjectRuntimeOption?>(null) }
    val pick = androidx.activity.compose.rememberLauncherForActivityResult(androidx.activity.result.contract.ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        files = (files + uris.filter { it !in files }).take(CoordinatorClient.MAX_FILES)
    }
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        // Pictures are the same 56 dp thumbnails as the main composer (plain: upload happens at send); other files stay chips.
        val pictures = files.filter { u -> context.contentResolver.getType(u)?.startsWith("image/") == true }
        if (pictures.isNotEmpty()) com.allternit.core.design.AttachmentThumbStrip(
            items = pictures.map { u -> com.allternit.core.design.ThumbItem(u.toString(), CoordinatorClient.fileName(context, u), u.toString(), null) },
            onRemove = { t -> if (!busy) files = files.filter { it.toString() != t.id } },
            modifier = Modifier.fillMaxWidth(),
        )
        // Contract E: the Runtimes picker and the sticky "To: <runtime>" chip (cleared by its x).
        if (onSendToRuntime != null && runtimes.isNotEmpty()) {
            Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp), verticalAlignment = Alignment.CenterVertically) {
                val t = target
                if (t != null) Row(
                    Modifier.clip(RoundedCornerShape(14.dp)).background(c.fillNeutral).border(1.dp, c.borderSubtle, RoundedCornerShape(14.dp)).padding(start = 10.dp, end = 4.dp).heightIn(min = 32.dp).testTag("projectComposerTo"),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("To: ${t.name}", color = c.textPrimary, fontSize = 13.sp, maxLines = 1)
                    Text("×", color = c.textSecondary, fontSize = 16.sp, modifier = Modifier.clip(CircleShape).clickable(role = androidx.compose.ui.semantics.Role.Button, onClickLabel = "Clear runtime") { target = null }.padding(horizontal = 8.dp, vertical = 4.dp))
                } else {
                    Text("Send to", color = c.textTertiary, fontSize = 12.sp)
                    runtimes.forEach { r ->
                        Text(r.name, color = c.textSecondary, fontSize = 13.sp, maxLines = 1,
                            modifier = Modifier.clip(RoundedCornerShape(14.dp)).border(1.dp, c.borderSubtle, RoundedCornerShape(14.dp)).clickable(role = androidx.compose.ui.semantics.Role.Button, onClickLabel = "Send to ${r.name}") { target = r }.heightIn(min = 32.dp).padding(horizontal = 10.dp, vertical = 6.dp))
                    }
                }
            }
        }
        val others = files - pictures.toSet()
        if (others.isNotEmpty()) Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            others.forEach { u ->
                Row(
                    Modifier.clip(RoundedCornerShape(14.dp)).background(c.fillNeutral).border(1.dp, c.borderSubtle, RoundedCornerShape(14.dp)).padding(start = 10.dp, end = 4.dp).heightIn(min = 32.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(CoordinatorClient.fileName(context, u), color = c.textPrimary, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.widthIn(max = 160.dp))
                    Text("×", color = c.textSecondary, fontSize = 16.sp, modifier = Modifier.clip(CircleShape).clickable(enabled = !busy, role = androidx.compose.ui.semantics.Role.Button, onClickLabel = "Remove file") { files = files - u }.padding(horizontal = 8.dp, vertical = 4.dp))
                }
            }
        }
        // Runtimes take text only: attach is off while "To:" is set, and files already attached block send (never dropped).
        val runtimeFilesBlocked = target != null && onSendToRuntime != null && files.isNotEmpty()
        if (target != null && onSendToRuntime != null) {
            Text("Runtimes take text only. Clear To: to attach files", color = c.textSecondary, fontSize = 12.sp, modifier = Modifier.padding(bottom = 6.dp).testTag("projectComposerRuntimeTextOnly"))
        }
        Row(
            Modifier.fillMaxWidth().clip(RoundedCornerShape(22.dp)).background(c.fillNeutral).border(1.dp, c.borderSubtle, RoundedCornerShape(22.dp)).padding(start = 4.dp, end = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            LibraryIconButton(DesignR.drawable.ph_paperclip, "Attach files", "projectComposerAttach", enabled = target == null && !busy && !sending && files.size < CoordinatorClient.MAX_FILES) { pick.launch(arrayOf("*/*")) }
            Box(Modifier.weight(1f).padding(vertical = 12.dp)) {
                if (text.isEmpty()) Text("Ask your coordinator a question or start work…", color = c.textTertiary, fontSize = 15.sp)
                BasicTextField(text, { text = it }, textStyle = TextStyle(color = c.textPrimary, fontSize = 15.sp), cursorBrush = SolidColor(c.textPrimary), modifier = Modifier.fillMaxWidth().testTag("projectComposerInput"))
            }
            LibraryIconButton(DesignR.drawable.ph_arrow_up, "Send", "projectComposerSend", enabled = text.isNotBlank() && !sending && !busy && !runtimeFilesBlocked) {
                val t = text.trim()
                val to = target
                if (to != null && onSendToRuntime != null) { onSendToRuntime(to.id, t); text = ""; return@LibraryIconButton }
                busy = true
                scope.launch {
                    if (onSend(t, files)) { text = ""; files = emptyList() }
                    busy = false
                }
            }
        }
    }
}

// MARK: - Delegate (work views: By worker / List, calm cards, hybrid approval)

private data class DelegateTask(val id: String, val title: String, val estimateMin: Int?)
private data class DelegateQueueItem(val threadId: String?, val taskId: String?, val title: String, val status: String, val estimateMin: Int?)
private data class DelegateWorker(
    val id: String, val name: String, val kind: String, val kindLabel: String, val running: Boolean, val onTeam: Boolean,
    val assignable: Boolean, val unavailableReason: String?, val costPerTaskCents: Double?, val costBasis: String, val planName: String?,
    val busyMinutes: Int?, val queue: List<DelegateQueueItem>,
)

/** One card: an unassigned task (status "todo") or a queue item on a worker. */
private data class DelegateCard(val key: String, val task: DelegateTask?, val threadId: String?, val title: String, val status: String, val worker: DelegateWorker?, val estimateMin: Int?)

private val delegateKindOrder = listOf("bot", "subagent", "terminal", "vendor")
private fun delegateKindHeading(kind: String) = when (kind) {
    "bot" -> "Bots"; "subagent" -> "Subagents of Al"; "terminal" -> "Terminal agents"; "vendor" -> "Vendor agents"; else -> "Other workers"
}

private fun parseDelegateWorker(b: JsonObject, legacy: Boolean): DelegateWorker? {
    val id = b.str("id") ?: return null
    return DelegateWorker(
        id = id, name = b.str("name") ?: "Bot",
        kind = b.str("kind") ?: "bot", kindLabel = b.str("kindLabel") ?: "Bot",
        running = b.bool("running") ?: false,
        onTeam = if (legacy) true else b.bool("onTeam") ?: true,
        assignable = b.bool("assignable") ?: true, unavailableReason = b.str("unavailableReason"),
        costPerTaskCents = b.num("costPerTaskCents")?.toDouble(), costBasis = b.str("costBasis") ?: "measured", planName = b.str("planName"),
        busyMinutes = b.num("busyMinutes")?.toInt(),
        queue = b.list("queue").map { q -> DelegateQueueItem(q.str("threadId"), q.str("taskId"), q.str("title") ?: "", q.str("status") ?: "", q.num("estimateMin")?.toInt()) },
    )
}

private fun delegateCostLine(w: DelegateWorker): String? = when {
    w.costBasis == "plan" -> "your ${w.planName ?: "plan"} plan"
    w.costPerTaskCents != null -> String.format(Locale.US, "about \$%.2f a task", w.costPerTaskCents / 100.0)
    else -> null
}

private fun delegateLoadLine(w: DelegateWorker): String {
    val n = w.queue.count { it.status != "resolved" }
    val load = if (n == 0) "free" else "$n task${if (n == 1) "" else "s"}${w.busyMinutes?.takeIf { it > 0 }?.let { ", about $it min" } ?: ""}"
    return listOfNotNull(w.kindLabel, load, delegateCostLine(w)).joinToString(" · ")
}

private fun delegateStatusIcon(status: String): Int = when (status) {
    "working" -> DesignR.drawable.ph_arrows_clockwise
    "waiting" -> DesignR.drawable.ph_hourglass
    "resolved" -> DesignR.drawable.ph_check_circle
    "queued" -> DesignR.drawable.ph_clock
    else -> DesignR.drawable.ph_circle_dashed
}

private fun delegateStatusLabel(status: String) = when (status) {
    "working" -> "Working"; "waiting" -> "Needs you"; "resolved" -> "Done"; "queued" -> "Queued"; else -> "Not handed out"
}

@Composable
fun DelegatePane(coordinatorId: String, onClose: () -> Unit, onOpenThread: ((String) -> Unit)? = null) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var auto by remember { mutableStateOf(false) }
    var tasks by remember { mutableStateOf<List<DelegateTask>>(emptyList()) }
    var workers by remember { mutableStateOf<List<DelegateWorker>>(emptyList()) }
    var threads by remember { mutableStateOf<List<ProjectThread>>(emptyList()) }
    var canStartSubagent by remember { mutableStateOf(false) }
    var loaded by remember { mutableStateOf(false) }
    var loadFailed by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var reload by remember { mutableIntStateOf(0) }
    var newTask by remember { mutableStateOf("") }
    var mode by remember { mutableIntStateOf(0) }
    var assignFor by remember { mutableStateOf<DelegateTask?>(null) }
    var subagentFor by remember { mutableStateOf<DelegateTask?>(null) }
    var subagentName by remember { mutableStateOf("Researcher") }
    var detail by remember { mutableStateOf<DelegateCard?>(null) }
    val base = "projects/${LibraryNet.escape(coordinatorId)}/delegate"
    BackHandler(onBack = onClose)
    LaunchedEffect(reload) {
        while (true) {
            when (val r = ProjectRuntime.get(base)) {
                is ApiResult.Ok -> {
                    val o = r.value.obj
                    auto = o.bool("auto") ?: false
                    tasks = o.list("tasks").mapNotNull { t -> t.str("id")?.let { DelegateTask(it, t.str("title") ?: "", t.num("estimateMin")?.toInt()) } }
                    val rawWorkers = o.list("workers")
                    workers = if (rawWorkers.isNotEmpty()) rawWorkers.mapNotNull { parseDelegateWorker(it, false) } else o.list("bots").mapNotNull { parseDelegateWorker(it, true) }
                    canStartSubagent = o.bool("canStartSubagent") ?: false
                    error = o.str("autoError")
                    loadFailed = null
                    threads = CoordinatorClient.threads(coordinatorId)
                }
                else -> {
                    val msg = "Couldn't load Delegate. ${r.friendly("load Delegate")}"
                    if (workers.isNotEmpty() || tasks.isNotEmpty()) error = msg else loadFailed = msg
                }
            }
            loaded = true
            kotlinx.coroutines.delay(10_000)
        }
    }
    fun act(fail: String, block: suspend () -> ApiResult<*>) {
        scope.launch { if (block() !is ApiResult.Ok) error = fail else reload += 1 }
    }
    fun approve(t: ProjectThread) {
        scope.launch {
            when (ThreadApprovalClient.approve(t.id, t.resultRevision)) {
                ApproveOutcome.Approved -> { error = null; reload += 1 }
                ApproveOutcome.Stale -> { error = "This result changed. Check the latest and approve again."; reload += 1 }
                ApproveOutcome.SignInRequired -> error = "Sign in as the project owner to approve."
                ApproveOutcome.Forbidden -> error = "Only the owner can approve this step."
                ApproveOutcome.Failed -> error = "Couldn't approve. Check your connection and try again."
            }
        }
    }
    val threadById = threads.associateBy { it.id }
    fun threadFor(card: DelegateCard): ProjectThread? = card.threadId?.let { threadById[it] }
    val removeTask: (DelegateTask) -> Unit = { t -> act("Couldn't remove ${t.title}. Try again.") { ProjectRuntime.send("DELETE", "$base/tasks/${LibraryNet.escape(t.id)}") } }
    val todoCards = tasks.map { DelegateCard("task-${it.id}", it, null, it.title, "todo", null, it.estimateMin) }
    val workerCards = workers.flatMap { w ->
        w.queue.mapIndexed { i, q -> DelegateCard("q-${w.id}-${q.threadId ?: q.taskId ?: i}", null, q.threadId, q.title, q.status, w, q.estimateMin) }
    }
    val allCards = todoCards + workerCards
    val shownWorkers = workers.filter { it.onTeam || it.queue.isNotEmpty() }

    Column(Modifier.fillMaxSize().background(c.bgPrimary).statusBarsPadding().navigationBarsPadding().testTag("projectDelegate")) {
        LibraryHeader("Delegate", subtitle = if (auto) "New tasks go to whoever is free first" else "Tap Assign to hand a task to a worker", onBack = onClose, trailing = {
            Text(
                if (auto) "Auto ✓" else "Auto", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold,
                modifier = Modifier.clip(CircleShape).background(c.fillNeutral).testTag("delegateAuto")
                    .clickable { val next = !auto; act("Couldn't change Auto. Try again.") { ProjectRuntime.send("PUT", "$base/auto", buildJsonObject { put("auto", next) }) } }
                    .padding(horizontal = 12.dp, vertical = 10.dp),
            )
        })
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            SlidingSegmented(listOf("By worker", "List"), mode, { mode = it }, itemTag = { if (it == 0) "delegateByWorker" else "delegateList" })
            error?.let { Text(it, color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.testTag("delegateError")) }
            when {
                !loaded -> SkeletonRows(3)
                loadFailed != null -> ErrorRetry(loadFailed!!, onRetry = { loadFailed = null; loaded = false; reload += 1 })
                else -> {
                    if (allCards.isEmpty() && shownWorkers.isEmpty()) {
                        EmptyBox("Nothing to hand out", "Add a task below, or ask Al to plan the work.", art = EmptyArtKind.Sheets, panel = true)
                    } else if (mode == 0) {
                        SectionLabel("Not handed out (${todoCards.size})")
                        if (todoCards.isEmpty()) InlineEmpty("Everything is handed out", art = EmptyArtKind.Sheets)
                        todoCards.forEach { DelegateCardView(it, threadFor(it), { detail = it }, { t -> assignFor = t }, { t -> approve(t) }, removeTask) }
                        shownWorkers.forEach { w ->
                            Column(Modifier.padding(top = 12.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                Text(w.name, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                                Text(delegateLoadLine(w), color = c.textSecondary, fontSize = 12.sp)
                            }
                            val cards = workerCards.filter { it.worker?.id == w.id }
                            if (cards.isEmpty()) Text("Nothing assigned yet.", color = c.textTertiary, fontSize = 13.sp)
                            cards.forEach { DelegateCardView(it, threadFor(it), { detail = it }, { t -> assignFor = t }, { t -> approve(t) }, null) }
                        }
                    } else {
                        SectionLabel("All tasks (${allCards.size})")
                        allCards.forEach { DelegateCardView(it, threadFor(it), { detail = it }, { t -> assignFor = t }, { t -> approve(t) }, if (it.task != null) removeTask else null) }
                    }
                }
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
                Box(Modifier.weight(1f)) { LibraryField("", newTask, "Add a task", "delegateNewTask") { newTask = it } }
                TextButton(enabled = newTask.isNotBlank(), onClick = {
                    val title = newTask.trim(); newTask = ""
                    act("Couldn't add that task. Try again.") { ProjectRuntime.send("POST", "$base/tasks", buildJsonObject { put("title", title); put("estimateMin", JsonNull) }) }
                }) { Text("Add") }
            }
        }
    }
    detail?.let { card ->
        DelegateDetailSheet(
            card = card, thread = threadFor(card), threads = threads, coordinatorId = coordinatorId,
            onDismiss = { detail = null }, onApprove = { t -> detail = null; approve(t) },
            onOpenThread = onOpenThread?.let { open -> { id: String -> detail = null; open(id) } },
        )
    }
    assignFor?.let { t ->
        LibrarySheet("Assign to…", "delegateAssignSheet", onDismiss = { assignFor = null }) {
            Column(Modifier.padding(horizontal = 16.dp).padding(bottom = 20.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                if (workers.isEmpty() && !canStartSubagent) Text("Add a bot to this project to hand tasks to.", color = c.textSecondary, fontSize = 14.sp)
                val kinds = delegateKindOrder + workers.map { it.kind }.filter { it !in delegateKindOrder }.distinct()
                kinds.forEach { kind ->
                    val group = workers.filter { it.kind == kind }
                    if (group.isNotEmpty()) {
                        Text(delegateKindHeading(kind), color = c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.padding(top = 6.dp))
                        group.forEach { w ->
                            val ok = w.assignable
                            Row(
                                Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).testTag("delegateAssign${w.id}")
                                    .clickable(enabled = ok) {
                                        assignFor = null
                                        act("Couldn't hand ${t.title} to ${w.name}. Try again.") { ProjectRuntime.send("POST", "$base/tasks/${LibraryNet.escape(t.id)}/assign", buildJsonObject { put("workerId", w.id) }) }
                                    }
                                    .padding(horizontal = 12.dp, vertical = 10.dp),
                                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
                            ) {
                                Icon(painterResource(DesignR.drawable.ph_cpu), null, tint = if (ok) c.textPrimary else c.textTertiary, modifier = Modifier.size(18.dp))
                                Column(Modifier.weight(1f)) {
                                    Text(w.name, color = if (ok) c.textPrimary else c.textTertiary, fontSize = 15.sp)
                                    val sub = if (!ok) w.unavailableReason ?: "Not available right now." else if (!w.onTeam) "Joins this project when you assign" else null
                                    sub?.let { Text(it, color = c.textTertiary, fontSize = 12.sp) }
                                }
                            }
                        }
                    }
                }
                if (canStartSubagent) {
                    LibraryRowButton("Let Al start a new subagent", DesignR.drawable.ph_sparkle, "delegateStartSubagent") {
                        assignFor = null
                        subagentName = "Researcher"
                        subagentFor = t
                    }
                }
            }
        }
    }
    // "Let Al start a new subagent" asks for the subagent's name first (web and iOS do the same).
    subagentFor?.let { t ->
        androidx.compose.material3.AlertDialog(
            onDismissRequest = { subagentFor = null },
            title = { Text("Name the new subagent") },
            text = { LibraryField("", subagentName, "Researcher", "delegateSubagentName") { subagentName = it } },
            confirmButton = {
                TextButton(enabled = subagentName.isNotBlank(), onClick = {
                    val name = subagentName.trim().take(40)
                    subagentFor = null
                    act("Couldn't start a subagent for ${t.title}. Try again.") {
                        ProjectRuntime.send("POST", "$base/tasks/${LibraryNet.escape(t.id)}/assign", buildJsonObject { putJsonObject("startSubagent") { put("name", name) } })
                    }
                }, modifier = Modifier.testTag("delegateSubagentStart")) { Text("Start") }
            },
            dismissButton = { TextButton(onClick = { subagentFor = null }) { Text("Cancel") } },
        )
    }
}

/** A calm card: one grey status icon, title (2 lines), result (3 lines), worker line, one action. */
@Composable
private fun DelegateCardView(
    card: DelegateCard, thread: ProjectThread?, onOpen: () -> Unit,
    onAssign: (DelegateTask) -> Unit, onApprove: (ProjectThread) -> Unit, onRemove: ((DelegateTask) -> Unit)?,
) {
    val c = AllternitTheme.colors
    val needsApproval = thread?.needsApproval == true
    val resultText = if (card.status == "waiting" || card.status == "resolved" || needsApproval) thread?.statusLine else null
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.fillNeutral).testTag("delegateCard${card.key}").clickable(onClick = onOpen).padding(start = 12.dp, top = 10.dp, bottom = 10.dp, end = 6.dp),
        verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Icon(painterResource(delegateStatusIcon(card.status)), delegateStatusLabel(card.status), tint = c.textTertiary, modifier = Modifier.padding(top = 2.dp).size(18.dp))
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
            Text(card.title, color = c.textPrimary, fontSize = 14.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
            resultText?.let { Text(it, color = c.textSecondary, fontSize = 12.5.sp, maxLines = 3, overflow = TextOverflow.Ellipsis) }
            val meta = listOfNotNull(card.worker?.name, card.estimateMin?.let { "~$it min" }, if (card.task != null) null else delegateStatusLabel(card.status)).joinToString(" · ")
            if (meta.isNotEmpty()) Text(meta, color = c.textTertiary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        when {
            card.task != null -> {
                TextButton(onClick = { onAssign(card.task) }) { Text("Assign") }
                onRemove?.let { rm -> com.allternit.core.design.HoldButton("Hold to remove ${card.title}", "delegateRemove${card.title}", Modifier.weight(1f), danger = true) { rm(card.task) } }
            }
            needsApproval && thread != null && thread.resultKind == "document" -> TextButton(onClick = onOpen) { Text("Review") }
            needsApproval && thread != null -> TextButton(onClick = { onApprove(thread) }) { Text("Approve") }
        }
    }
}

@Composable
private fun DelegateDetailSheet(
    card: DelegateCard, thread: ProjectThread?, threads: List<ProjectThread>, coordinatorId: String,
    onDismiss: () -> Unit, onApprove: (ProjectThread) -> Unit, onOpenThread: ((String) -> Unit)?,
) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var asking by remember { mutableStateOf(false) }
    var feedback by remember { mutableStateOf("") }
    var note by remember { mutableStateOf<String?>(null) }
    val deps = thread?.dependsOn.orEmpty().map { id -> (threads.firstOrNull { it.id == id }?.title ?: "Another step") to (thread?.dependencyConditions?.get(id) ?: "result") }
    val waitsFor = deps.map { (title, cond) -> if (cond == "approval") "$title (once you approve it)" else "$title (once it is done)" }
    val result = thread?.statusLine
    LibrarySheet(card.title.take(40), "delegateDetailSheet", onDismiss = onDismiss, trailing = LibrarySheetAction("Done", bold = true, onClick = onDismiss)) {
        Column(Modifier.padding(horizontal = 20.dp).padding(bottom = 24.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Icon(painterResource(delegateStatusIcon(card.status)), null, tint = c.textTertiary, modifier = Modifier.size(18.dp))
                Text(listOfNotNull(delegateStatusLabel(card.status), card.worker?.name).joinToString(" · "), color = c.textSecondary, fontSize = 13.sp)
            }
            Text(card.title, color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
            if (!result.isNullOrBlank()) Text(result, color = c.textPrimary, fontSize = 14.sp, modifier = Modifier.testTag("delegateDetailResult"))
            Text("Waits for", color = c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
            Text(if (waitsFor.isEmpty()) "Nothing" else waitsFor.joinToString("\n"), color = c.textPrimary, fontSize = 14.sp)
            Text("Starts when", color = c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
            Text(
                when {
                    waitsFor.isNotEmpty() -> deps.joinToString(" and ") { (title, cond) -> if (cond == "approval") "$title is approved" else "$title is done" }
                    card.status == "todo" -> "As soon as you hand it to a worker"
                    else -> "Right away"
                },
                color = c.textPrimary, fontSize = 14.sp,
            )
            note?.let { Text(it, color = c.textSecondary, fontSize = 13.sp) }
            if (thread != null) {
                if (thread.needsApproval) LibraryRowButton("Approve", DesignR.drawable.ph_check, "delegateDetailApprove") { onApprove(thread) }
                LibraryRowButton("Ask for changes", DesignR.drawable.ph_chat_text, "delegateDetailChanges") { asking = !asking }
                if (asking) {
                    LibraryField("", feedback, "What should change?", "delegateDetailFeedback", singleLine = false, minHeight = 80) { feedback = it }
                    TextButton(enabled = feedback.isNotBlank(), onClick = {
                        val text = feedback.trim()
                        scope.launch {
                            // The user's own words, as a user message on that task's thread (not a coordinator message).
                            val sid = thread.sessionId
                            val ok = sid != null && CoordinatorClient.sendToThread(sid, text)
                            note = if (ok) "Sent to the thread." else if (sid == null) "This step hasn't started a chat yet. Open the thread once it has." else "Couldn't send that. Try again."
                            if (ok) { feedback = ""; asking = false }
                        }
                    }) { Text("Send") }
                }
                if (onOpenThread != null) LibraryRowButton("Open thread", DesignR.drawable.ph_arrow_right, "delegateDetailOpen") { onOpenThread(thread.id) }
            }
        }
    }
}

// MARK: - Memory (iOS ProjectMemorySheet)

@Composable
fun ProjectMemorySheet(sessionIds: Set<String>, onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    var facts by remember { mutableStateOf<List<String>?>(null) }
    LaunchedEffect(sessionIds) { facts = CoordinatorClient.memoryFacts(sessionIds) }
    LibrarySheet("Memory", "projectMemorySheet", onDismiss = onDismiss, trailing = LibrarySheetAction("Done", bold = true, onClick = onDismiss)) {
        Column(Modifier.padding(horizontal = 20.dp).padding(bottom = 24.dp).heightIn(min = 200.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            when {
                facts == null -> LibrarySpinner("Loading memory")
                facts!!.isEmpty() -> {
                    FriendlyState(FriendlyStyle.Empty, "No memory yet", "Facts from this project's chats show here after a few turns.", art = EmptyArtKind.Memory, panel = true, icon = {})
                }
                else -> facts!!.forEach { Text(it, color = c.textPrimary, fontSize = 14.sp) }
            }
        }
    }
}

// MARK: - Add files (iOS: Photos (up to 5) or Files → POST uploads → POST cowork/projects/<id>/files)

suspend fun attachProjectFile(context: Context, projectId: String, uri: Uri, fallbackName: String): String? = withContext(Dispatchers.IO) {
    val resolver = context.contentResolver
    val name = resolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) it.getString(0) else null } ?: fallbackName
    val mime = resolver.getType(uri) ?: "application/octet-stream"
    val bytes = runCatching { resolver.openInputStream(uri)?.use { it.readBytes() } }.getOrNull() ?: return@withContext "Couldn't read that file."
    val up = ProjectRuntime.send("POST", "uploads", buildJsonObject { put("name", name); put("mediaType", mime); put("dataBase64", Base64.encodeToString(bytes, Base64.NO_WRAP)) })
    val o = (up as? ApiResult.Ok)?.value.obj ?: return@withContext "Couldn't attach $name: ${up.friendly("attach it")}"
    val rec = ProjectRuntime.send("POST", "cowork/projects/${LibraryNet.escape(projectId)}/files", buildJsonObject {
        put("name", name); o.str("url")?.let { put("url", it) }; o.str("uploadId")?.let { put("upload_id", it) }; put("media_type", mime)
    })
    if (rec is ApiResult.Ok) null else "Couldn't attach $name: ${rec.friendly("attach it")}"
}

// MARK: - Folder picker (iOS ProjectFolderPickerSheet)

data class PickedFolder(val path: String, val name: String)

private data class FolderNode(val name: String, val absolute: String, val relative: String?)

/**
 * Browses the computer's folders like iOS: the root from `GET v1/path` (`directory`), each level
 * from `GET v1/file/tree?path=` (directories only), "Use this folder"; or a typed full path.
 */
@Composable
fun ProjectFolderPickerSheet(projectTitle: String, runtimeGet: RuntimeGet, onPick: (PickedFolder) -> Unit, onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    var root by remember { mutableStateOf<String?>(null) }
    var rootError by remember { mutableStateOf<String?>(null) }
    var stack by remember { mutableStateOf<List<FolderNode>>(emptyList()) }
    var children by remember { mutableStateOf<List<FolderNode>?>(null) }
    var levelError by remember { mutableStateOf<String?>(null) }
    var retry by remember { mutableIntStateOf(0) }
    var typed by remember { mutableStateOf("") }
    var typedError by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(retry) {
        rootError = null
        runtimeGet("/v1/path").onSuccess { root = it.obj.str("directory") }.onFailure { rootError = "Connect a computer or Allternit Cloud to pick a folder." }
    }
    val here = stack.lastOrNull()
    LaunchedEffect(root, here, retry) {
        if (root == null) return@LaunchedEffect
        children = null; levelError = null
        val q = here?.relative?.let { "?path=" + Uri.encode(it) } ?: ""
        runtimeGet("/v1/file/tree$q").onSuccess { el ->
            children = el.listUnder("nodes", "files").filter { it.str("type") == "directory" }
                .map { FolderNode(it.str("name") ?: "", it.str("absolute") ?: it.str("path") ?: "", it.str("path")) }
        }.onFailure { levelError = "Couldn't load this folder. ${it.message ?: ""}".trim() }
    }
    fun finish(path: String) { val p = path.trimEnd('/').ifEmpty { "/" }; onPick(PickedFolder(p, p.substringAfterLast('/').ifEmpty { p })) }
    LibrarySheet("Folder for $projectTitle", "projectFolderPicker", onDismiss = onDismiss, leading = LibrarySheetAction("Cancel", onClick = onDismiss)) {
        Column(Modifier.padding(horizontal = 20.dp).padding(bottom = 24.dp).heightIn(min = 320.dp).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text("Path on your computer", color = c.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
            LibraryField("", typed, "/Users/you/project", "projectFolderTyped") { typed = it; typedError = null }
            TextButton(enabled = typed.isNotBlank(), onClick = {
                val t = typed.trim()
                if (t.startsWith("/") || t.startsWith("~") || t.contains(":\\") || t.contains(":/")) finish(t) else typedError = "Enter the full path, starting with /."
            }) { Text("Use this path") }
            typedError?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 12.sp) }
            Text("On your computer", color = c.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
            when {
                rootError != null -> Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(rootError!!, color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.weight(1f))
                    TextButton(onClick = { retry += 1 }) { Text("Retry") }
                }
                root == null -> Text("Connecting…", color = c.textSecondary, fontSize = 14.sp)
                else -> {
                    val currentAbs = here?.absolute ?: root!!
                    if (stack.isNotEmpty()) TextButton(onClick = { stack = stack.dropLast(1) }) { Text("‹ ${stack.dropLast(1).lastOrNull()?.name ?: root!!.substringAfterLast('/')}") }
                    LibraryRowButton("Use this folder", DesignR.drawable.ph_check, "projectFolderUse") { finish(currentAbs) }
                    Text(currentAbs, color = c.textTertiary, fontSize = 12.sp, fontFamily = FontFamily.Monospace)
                    when {
                        levelError != null -> Row(verticalAlignment = Alignment.CenterVertically) {
                            Text(levelError!!, color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.weight(1f))
                            TextButton(onClick = { retry += 1 }) { Text("Retry") }
                        }
                        children == null -> LibrarySpinner("Loading folders")
                        children!!.isEmpty() -> Text("No folders inside.", color = c.textTertiary, fontSize = 14.sp)
                        else -> children!!.forEach { f ->
                            Row(
                                Modifier.fillMaxWidth().heightIn(min = 44.dp).clip(RoundedCornerShape(10.dp)).testTag("projectFolderRow${f.name}").clickable { stack = stack + f }.padding(horizontal = 8.dp),
                                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp),
                            ) {
                                Text("📁", fontSize = 16.sp)
                                Text(f.name, color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f))
                                Icon(painterResource(DesignR.drawable.ph_arrow_right), null, tint = c.textTertiary, modifier = Modifier.size(14.dp))
                            }
                        }
                    }
                }
            }
            Spacer(Modifier.width(1.dp))
        }
    }
}

/** iOS stores the picked folder per device (`allternit-bot-project-device`), keyed by project id. */
object ProjectDeviceFolder {
    private fun prefs(context: Context) = context.getSharedPreferences("allternit-bot-project-device", Context.MODE_PRIVATE)
    fun get(context: Context, projectId: String): String? = prefs(context).getString(projectId, null)
    fun set(context: Context, projectId: String, path: String?) { prefs(context).edit().apply { if (path == null) remove(projectId) else putString(projectId, path) }.apply() }
}
