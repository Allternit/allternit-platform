package com.allternit.feature.artifacts

import android.annotation.SuppressLint
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.wrapContentSize
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.allternit.core.api.ApiCall
import com.allternit.core.api.RuntimeProxy
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.FriendlyState
import com.allternit.core.design.FriendlyStyle
import com.allternit.core.design.R as DesignR
import com.allternit.feature.chat.RelayPick
import com.allternit.feature.chat.RuntimeRelay
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/** One answer page (platform #3573 `AnswerPage`, camelCase). */
data class AnswerPage(
    val id: String,
    val title: String,
    val publishedAt: String?,
    val updatedAt: String?,
    /** `https://artifacts.allternit.com/<file>` when published; null for a page only on the computer. */
    val url: String?,
    val local: Boolean,
    val kind: String?,
    val lead: String?,
)

/** What a Pages call found. */
internal sealed interface PagesResult<out T> {
    data class Ok<T>(val value: T) : PagesResult<T>
    /** No computer on the account, or none answering: the calm "Pages live on your computer" state. */
    data object NoComputer : PagesResult<Nothing>
    /** The computer is older than platform #3573 (404 on the route). */
    data object NeedsUpdate : PagesResult<Nothing>
    data class Failed(val message: String) : PagesResult<Nothing>
}

/**
 * `GET /api/v1/answer-pages` and `/:id/html` on the user's computer through the runtime relay (Desktop
 * `answer-pages/client.ts`, iOS the same). The relay envelope goes to [RuntimeProxy.url].
 */
internal object AnswerPagesClient {
    private const val PAGE_LIMIT = 50

    private suspend fun call(relay: RuntimeRelay, path: String, accept: String): PagesResult<ByteArray> {
        val runtimeId = when (val pick = relay.resolve()) {
            is RelayPick.Computer -> pick.runtimeId
            RelayPick.NoComputer, RelayPick.Unreachable -> return PagesResult.NoComputer
            is RelayPick.Failed -> return if (pick.gate) PagesResult.NoComputer else PagesResult.Failed(pick.message)
        }
        val envelope = buildJsonObject {
            put("method", "GET")
            put("path", path)
            put("headers", buildJsonObject { put("accept", accept) })
            put("bodyEncoding", "utf8")
        }.toString()
        val request = ApiCall.request("POST", RuntimeProxy.url(LibraryNet.config, runtimeId), envelope, accept = accept)
        return withContext(Dispatchers.IO) {
            runCatching { LibraryNet.okHttp.newCall(request).execute().use { it.code to (it.body?.bytes() ?: ByteArray(0)) } }
        }.fold(
            onSuccess = { (code, body) ->
                when {
                    code in 200..299 -> { relay.markReachable(runtimeId); PagesResult.Ok(body) }
                    code == 404 -> PagesResult.NeedsUpdate
                    code == 503 -> { relay.markUnreachable(runtimeId); PagesResult.NoComputer }
                    else -> PagesResult.Failed("Couldn't load your pages.")
                }
            },
            onFailure = { PagesResult.Failed("Could not connect to the server. Check your connection and try again.") },
        )
    }

    suspend fun list(relay: RuntimeRelay): PagesResult<List<AnswerPage>> =
        when (val r = call(relay, "/api/v1/answer-pages?limit=$PAGE_LIMIT", "application/json")) {
            is PagesResult.Ok -> runCatching {
                val pages = (Json.parseToJsonElement(r.value.decodeToString()) as JsonObject)["pages"] as? JsonArray
                PagesResult.Ok(pages.orEmpty().mapNotNull { el ->
                    val o = el as? JsonObject ?: return@mapNotNull null
                    AnswerPage(
                        id = o.str("id") ?: return@mapNotNull null,
                        title = o.str("title") ?: "Untitled page",
                        publishedAt = o.str("publishedAt"),
                        updatedAt = o.str("updatedAt"),
                        url = o.str("url"),
                        local = o.bool("local") == true,
                        kind = o.str("kind"),
                        lead = o.str("lead"),
                    )
                })
            }.getOrElse { PagesResult.Failed("Couldn't load your pages.") }
            PagesResult.NoComputer -> PagesResult.NoComputer
            PagesResult.NeedsUpdate -> PagesResult.NeedsUpdate
            is PagesResult.Failed -> r
        }

    suspend fun html(relay: RuntimeRelay, id: String): PagesResult<String> =
        when (val r = call(relay, "/api/v1/answer-pages/${LibraryNet.escape(id)}/html", "text/html")) {
            is PagesResult.Ok -> PagesResult.Ok(r.value.decodeToString())
            PagesResult.NoComputer -> PagesResult.NoComputer
            PagesResult.NeedsUpdate -> PagesResult.NeedsUpdate
            is PagesResult.Failed -> r
        }
}

/**
 * Pages chip content (R67; Desktop `PagesList.tsx`, iOS the same): the pages answer-me-with-html built on the
 * user's computer, newest first. Each card previews the real page, scaled, loaded only once it has been on screen;
 * a tap opens the whole page with Open in browser and Copy link. No computer: "Pages live on your computer".
 */
@Composable
fun PagesList(modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val relay = remember { RuntimeRelay(LibraryNet.okHttp, LibraryNet.config, context) }
    var result by remember { mutableStateOf<PagesResult<List<AnswerPage>>?>(null) }
    var attempt by remember { mutableStateOf(0) }
    var open by remember { mutableStateOf<AnswerPage?>(null) }
    LaunchedEffect(attempt) { result = AnswerPagesClient.list(relay) }
    Column(modifier.fillMaxWidth().testTag("pagesList"), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        when (val r = result) {
            null -> Text("Loading pages…", color = c.textTertiary, fontSize = 13.sp,
                modifier = Modifier.semantics { contentDescription = "Loading pages" })
            PagesResult.NoComputer -> FriendlyState(FriendlyStyle.Empty, "Pages live on your computer",
                "Pages the agent builds are kept on your computer. Connect one to see them here.",
                modifier = Modifier.testTag("pagesNoComputer")) {
                Icon(painterResource(DesignR.drawable.deck_page), null, tint = c.textSecondary)
            }
            PagesResult.NeedsUpdate -> FriendlyState(FriendlyStyle.Empty, "Update Allternit on your computer",
                "This computer is on an older version that can't list pages yet.") {
                Icon(painterResource(DesignR.drawable.deck_page), null, tint = c.textSecondary)
            }
            is PagesResult.Failed -> FriendlyState(FriendlyStyle.Error, "Couldn’t load your pages", r.message,
                actionTitle = "Try again", onAction = { result = null; attempt++ }, modifier = Modifier.testTag("pagesError")) {
                Icon(painterResource(DesignR.drawable.ph_warning), null, tint = c.textSecondary)
            }
            is PagesResult.Ok -> if (r.value.isEmpty()) {
                Text("No pages yet. Pages the agent builds show up here.", color = c.textTertiary, fontSize = 13.sp)
            } else r.value.forEach { p -> PageCard(p, relay) { open = p } }
        }
    }
    open?.let { PageReader(it, relay) { open = null } }
}

private const val THUMB_W = 760f
private const val THUMB_H = 475f

@SuppressLint("SetJavaScriptEnabled")
@Composable
private fun PageCard(p: AnswerPage, relay: RuntimeRelay, onOpen: () -> Unit) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(14.dp)
    // Lazy: the HTML is fetched and the WebView fed only once the card has been on screen.
    var visible by remember { mutableStateOf(false) }
    var html by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(visible) {
        if (visible && html == null) (AnswerPagesClient.html(relay, p.id) as? PagesResult.Ok)?.let { html = it.value }
    }
    val screenH = LocalView.current.resources.displayMetrics.heightPixels
    val updated = relativeTime(parseTime(p.updatedAt ?: p.publishedAt)).ifEmpty { "recently" }
    Column(Modifier.fillMaxWidth().clip(shape).background(c.bgPanel).border(BorderStroke(1.dp, c.borderSubtle), shape).testTag("page${p.id}")) {
        BoxWithConstraints(
            Modifier.fillMaxWidth().aspectRatio(THUMB_W / THUMB_H).clipToBounds().background(c.fillNeutral)
                .onGloballyPositioned { if (!visible) { val b = it.boundsInWindow(); if (b.bottom > 0f && b.top < screenH) visible = true } }
                .semantics(mergeDescendants = true) { contentDescription = "Preview of ${p.title}"; role = Role.Image },
        ) {
            val scale = maxWidth.value / THUMB_W
            AndroidView(
                modifier = Modifier.wrapContentSize(Alignment.TopStart, unbounded = true).requiredSize(THUMB_W.dp, THUMB_H.dp)
                    .graphicsLayer { scaleX = scale; scaleY = scale; transformOrigin = TransformOrigin(0f, 0f) },
                factory = { ctx ->
                    WebView(ctx).apply {
                        settings.javaScriptEnabled = true
                        settings.domStorageEnabled = false
                        settings.allowFileAccess = false
                        setBackgroundColor(0)
                        isFocusable = false
                        importantForAccessibility = android.view.View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
                        webViewClient = object : WebViewClient() {
                            override fun shouldOverrideUrlLoading(view: WebView, request: android.webkit.WebResourceRequest) = true
                        }
                    }
                },
                update = { w -> html?.let { h -> if (w.tag != h.hashCode()) { w.tag = h.hashCode(); w.loadDataWithBaseURL(null, h, "text/html", "utf-8", null) } } },
                onRelease = { it.destroy() },
            )
            // The preview never takes touches; this layer opens the page instead.
            Box(Modifier.matchParentSize().clickable(role = Role.Button, onClickLabel = "Open ${p.title}") { onOpen() })
        }
        Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            Column(Modifier.weight(1f)) {
                Text(p.title, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(listOfNotNull(p.kind?.replaceFirstChar { it.uppercase() }, if (p.local) "Only on your computer" else "Published", "Updated $updated").joinToString(" · "),
                    color = c.textTertiary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
    }
}

/** The whole page, full screen, with Open in browser and Copy link (both need a published URL). */
@SuppressLint("SetJavaScriptEnabled")
@Composable
private fun PageReader(p: AnswerPage, relay: RuntimeRelay, onClose: () -> Unit) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    var html by remember { mutableStateOf<String?>(null) }
    var failed by remember { mutableStateOf(false) }
    var copied by remember { mutableStateOf(false) }
    LaunchedEffect(p.id) {
        when (val r = AnswerPagesClient.html(relay, p.id)) { is PagesResult.Ok -> html = r.value; else -> failed = true }
    }
    BackHandler(onBack = onClose)
    Dialog(onDismissRequest = onClose, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Column(Modifier.fillMaxSize().background(c.bgPrimary).testTag("pageReader")) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("Close", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium,
                    modifier = Modifier.heightIn(min = 44.dp).clip(CircleShape).background(c.fillNeutral).clickable(onClickLabel = "Close page") { onClose() }
                        .padding(horizontal = 14.dp, vertical = 12.dp).testTag("pageClose"))
                Text(p.title, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
            }
            if (p.url != null) {
                Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    ReaderButton("Open in browser", "pageOpenBrowser") {
                        try { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(p.url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) } catch (_: ActivityNotFoundException) {}
                    }
                    ReaderButton(if (copied) "Copied" else "Copy link", "pageCopyLink") {
                        (context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager)?.setPrimaryClip(ClipData.newPlainText("Page link", p.url))
                        copied = true
                    }
                }
            } else {
                Text("Only on your computer. It has no link until it is published.", color = c.textTertiary, fontSize = 12.sp, modifier = Modifier.padding(horizontal = 14.dp, vertical = 4.dp))
            }
            Box(Modifier.fillMaxWidth().weight(1f)) {
                val h = html
                when {
                    h != null -> AndroidView(
                        modifier = Modifier.fillMaxSize(),
                        factory = { ctx ->
                            WebView(ctx).apply {
                                settings.javaScriptEnabled = true
                                settings.domStorageEnabled = false
                                settings.allowFileAccess = false
                                webViewClient = object : WebViewClient() {
                                    // Links leave the page for the browser; the reader stays on the page.
                                    override fun shouldOverrideUrlLoading(view: WebView, request: android.webkit.WebResourceRequest): Boolean {
                                        val u = request.url
                                        if (u.scheme == "http" || u.scheme == "https") {
                                            try { ctx.startActivity(Intent(Intent.ACTION_VIEW, u).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) } catch (_: ActivityNotFoundException) {}
                                        }
                                        return true
                                    }
                                }
                                loadDataWithBaseURL(null, h, "text/html", "utf-8", null)
                            }
                        },
                        onRelease = { it.destroy() },
                    )
                    failed -> Text("Couldn't open this page. Check that your computer is on, then try again.", color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.padding(16.dp))
                    else -> Text("Loading page…", color = c.textTertiary, fontSize = 13.sp, modifier = Modifier.padding(16.dp))
                }
            }
        }
    }
}

@Composable
private fun ReaderButton(label: String, tag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Text(label, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium,
        modifier = Modifier.heightIn(min = 44.dp).clip(CircleShape).background(c.fillNeutral).clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 12.dp).testTag(tag))
}
