@file:OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)

package com.allternit.feature.chat

import android.annotation.SuppressLint
import android.content.Context
import android.net.Uri
import android.os.SystemClock
import android.provider.Settings
import android.util.Log
import android.view.MotionEvent
import android.view.VelocityTracker
import android.view.View
import android.view.ViewConfiguration
import android.view.ViewGroup
import android.webkit.GeolocationPermissions
import android.webkit.JavascriptInterface
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.spring
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.unit.toSize
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.zIndex
import com.allternit.core.api.ApiJson
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.Haptics
import com.allternit.core.design.ProviderLogoMark
import com.allternit.core.design.VendorBotMark
import com.allternit.core.design.vendorBotLogoKey
import com.allternit.core.api.ApiResult
import com.allternit.feature.chat.runtimes.RuntimeSession
import com.allternit.feature.chat.runtimes.RuntimeSessionsClient
import com.allternit.core.design.R as DesignR
import java.lang.ref.WeakReference
import java.util.Locale
import java.util.TimeZone
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.roundToInt
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.add
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/*
 * In-chat MCP App host for answer cards (openui-channels step 22; web reference McpAppFrame `expandMotion="spring"`,
 * iOS McpAppHostView). One WebView per card lives in a layer over the whole chat (McpAppHostLayer), held by an
 * McpAppSession keyed by card id, never inside the card's composition. Collapsed, the view sits exactly over the
 * card's app slot; Expand animates that same view's bounds (offset + real width/height, never a scale) to the
 * bottom-sheet frame with a 420/38 spring, and collapse flies it back. Scrolling the card away or recomposing it
 * does not recreate or reload the view.
 */

/** The app host of the nearest [McpAppHostLayer]; null outside one (the card then shows a note instead of the app). */
val LocalMcpAppHost = staticCompositionLocalOf<McpAppHost?> { null }

/**
 * The inbox hooks of one card (Ready for you, step 23): [onInbox] runs its `inbox` buttons, [approve] replaces the direct
 * tool call of its `mutation` buttons with the inbox approve path. A card has an inbox item behind it, so the hooks are
 * per card (looked up by the card key), not per layer.
 */
class AnswerCardHooks(
    val onInbox: ((AnswerAction) -> Unit)? = null,
    val approve: (suspend (AnswerAction) -> String?)? = null,
)

/** Web APP_EXPAND_SPRING (stiffness 420, damping 38, mass 1): damping ratio 38 / (2 * sqrt(420)). */
private val EXPAND_SPRING = spring<Float>(dampingRatio = 0.927f, stiffness = 420f)
/** At most this many live app views; the least recently placed off-screen one is destroyed first. */
/** The built-in connector that draws runtime cards (contract D-c): first party, no third-party chrome. */
internal const val RUNTIMES_CONNECTOR = "allternit-runtimes"
/**
 * The delivery crew app (contract 9, 16): Allternit's own, and the only MCP app that gets WebView geolocation. Every other
 * app keeps `setGeolocationEnabled(false)`. Matched on the connector id AND the resource, so a vendor server that serves
 * the same `ui://` uri never qualifies.
 */
internal const val DELIVERY_CONNECTOR = "allternit-delivery"
/** A secure (https) origin for the delivery document, so the WebView treats it as a secure context for geolocation. */
private const val DELIVERY_ORIGIN = "https://delivery.allternit.invalid/"
internal const val RUNTIME_CARD_URI = "ui://allternit/runtime-card.v1.html"

private const val MAX_LIVE_APPS = 4
/** The View must finish ui/initialize within this window (web VIEW_INIT_TIMEOUT_MS). */
private const val VIEW_INIT_TIMEOUT_MS = 20_000L
/** The sheet's top edge sits this far below the top of the layer. */
private const val SHEET_TOP_DP = 12f
private const val JS_INTERFACE = "__allternitHost"
private const val JS_DELIVER = "__allternitDeliver"
private const val MAX_VIEW_MESSAGE_CHARS = 1_000_000
private const val TAG = "McpAppHost"

/**
 * Wrap a screen that shows answer cards in this. It holds the card apps' WebViews, the dim and the sheet over
 * [content]. [onReply] sends a chat turn (a `reply` button, an app's `ui/message`); [onInbox] handles `inbox`
 * buttons; [approve] replaces the direct tool call for an allowed `mutation` (the inbox approve path with
 * `contentHash`, used by the Ready sequence). Changing [resetKey] (another chat) destroys every app view.
 *
 * [onFeedDrag] / [onFeedFling]: a vertical drag that starts on a collapsed app the page can't scroll that way
 * scrolls the screen's list instead (delta and velocity in px, positive = toward the end; the drag returns what
 * the list consumed). [floating] draws over the collapsed apps but under the dim and sheet, inside the feed's
 * bounds ([McpAppHost.feedRect]): the list's floating controls (jump to latest) go there.
 */
@Composable
fun McpAppHostLayer(
    backend: ChatBackend,
    modifier: Modifier = Modifier,
    resetKey: Any? = null,
    onReply: ((String) -> Unit)? = null,
    onInbox: ((AnswerAction) -> Unit)? = null,
    onOpenTerminal: ((String) -> Unit)? = null,
    onOpenConnect: ((String) -> Unit)? = null,
    onOpenSession: ((String) -> Unit)? = null,
    isKnownPack: (String) -> Boolean = { false },
    approve: (suspend (AnswerAction) -> String?)? = null,
    hooksFor: ((cardKey: String) -> AnswerCardHooks?)? = null,
    onFeedDrag: ((Float) -> Float)? = null,
    onFeedFling: ((Float) -> Unit)? = null,
    floating: (@Composable BoxScope.() -> Unit)? = null,
    content: @Composable () -> Unit,
) {
    val context = LocalContext.current
    val view = LocalView.current
    val scope = rememberCoroutineScope()
    val host = remember(backend, resetKey) { McpAppHost(backend) }
    host.scope = scope
    host.context = context
    host.view = view
    // Delivery crew location: the Android runtime permission, asked the first time the delivery app wants a position.
    var locationReply by remember { mutableStateOf<((Boolean) -> Unit)?>(null) }
    val locationLauncher = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { granted ->
        locationReply?.invoke(granted[android.Manifest.permission.ACCESS_FINE_LOCATION] == true)
        locationReply = null
    }
    host.requestLocation = { reply ->
        if (com.allternit.feature.delivery.DeliveryTracking.hasLocationPermission(context)) reply(true)
        else {
            locationReply = reply
            locationLauncher.launch(arrayOf(android.Manifest.permission.ACCESS_FINE_LOCATION, android.Manifest.permission.ACCESS_COARSE_LOCATION))
        }
    }
    host.onReply = onReply
    host.onInbox = onInbox
    host.onOpenTerminal = onOpenTerminal
    host.onOpenConnect = onOpenConnect
    host.onOpenSession = onOpenSession
    host.isKnownPack = isKnownPack
    host.approve = approve
    host.hooksFor = hooksFor
    host.feedDrag = onFeedDrag
    host.feedFling = onFeedFling
    host.reducedMotion = remember(context) { animationsOff(context) }
    host.dark = AllternitTheme.colors.bgPrimary.luminance() < 0.5f
    host.density = LocalDensity.current.density
    DisposableEffect(host) { onDispose { host.destroyAll() } }
    BackHandler(enabled = host.expandedKey != null) { host.collapse() }
    Box(
        modifier.onGloballyPositioned {
            host.layerOrigin = it.positionInRoot()
            host.layerSize = it.size
        },
    ) {
        CompositionLocalProvider(LocalMcpAppHost provides host) { content() }
        McpAppOverlay(host)
        if (floating != null) {
            // Above the collapsed apps (zIndex 0.5), under the dim (1): the jump button is never covered by an app.
            Box(
                Modifier
                    .zIndex(0.75f)
                    .matchParentSize()
                    .placeRect { (host.feedRect ?: host.layerRect()).translate(-host.layerOrigin) },
            ) { floating() }
        }
    }
}

private fun animationsOff(context: Context): Boolean =
    runCatching { Settings.Global.getFloat(context.contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f }.getOrDefault(false)

/** The layer's state: live app sessions, which one is expanded, the flight progress and the geometry (root px). */
class McpAppHost internal constructor(internal val backend: ChatBackend) {
    internal var scope: CoroutineScope = MainScope()
    internal var context: Context? = null
    internal var view: View? = null
    /** Asks for while-in-use location (the delivery app only); the reply is true when granted. */
    internal var requestLocation: (((Boolean) -> Unit) -> Unit)? = null
    internal var onReply: ((String) -> Unit)? = null
    internal var onInbox: ((AnswerAction) -> Unit)? = null
    /** `allternit://code/terminal/<id>` from a first-party card: attach the Code terminal to that session and switch to Code. */
    internal var onOpenTerminal: ((String) -> Unit)? = null
    /** `allternit://connect/<pack>` from a first-party card: open Connections at that pack's sign-in. Null = not handled here. */
    internal var onOpenConnect: ((String) -> Unit)? = null
    /** `allternit://runtime-card/<id>` from a first-party card: open the chat (host session id) that holds that card. Null = not handled here. */
    internal var onOpenSession: ((String) -> Unit)? = null
    /** A pack the vendor catalog carries (a gateway runtime of the registry names it). */
    internal var isKnownPack: (String) -> Boolean = { false }
    internal var approve: (suspend (AnswerAction) -> String?)? = null
    internal var hooksFor: ((String) -> AnswerCardHooks?)? = null
    /** The `inbox` hook for one card: its own (Ready for you rows) first, then the layer's. */
    internal fun inboxHook(cardKey: String): ((AnswerAction) -> Unit)? = hooksFor?.invoke(cardKey)?.onInbox ?: onInbox
    internal fun approveHook(cardKey: String): (suspend (AnswerAction) -> String?)? = hooksFor?.invoke(cardKey)?.approve ?: approve
    internal var feedDrag: ((Float) -> Float)? = null
    internal var feedFling: ((Float) -> Unit)? = null
    internal var reducedMotion = false
    internal var dark = false
    internal var density = 1f

    private val byKey = LinkedHashMap<String, McpAppSession>()
    /** The sessions the overlay draws (one WebView each). */
    internal val live = mutableStateListOf<McpAppSession>()
    internal var expandedKey by mutableStateOf<String?>(null)
        private set
    /** The session whose box is out of its slot (expanded, or still flying back). */
    internal var flyingKey by mutableStateOf<String?>(null)
        private set
    internal val progress = Animatable(0f)
    internal var layerOrigin by mutableStateOf(Offset.Zero)
    internal var layerSize by mutableStateOf(IntSize.Zero)
    /** The chat feed's bounds: collapsed app views are clipped to it so they never draw over the banner or composer. */
    internal var feedRect by mutableStateOf<Rect?>(null)
    internal var sheetHeaderPx by mutableStateOf(0f)
    internal var sheetFootPx by mutableStateOf(0f)
    private var names: Map<String, String>? = null

    internal fun session(key: String, app: AnswerAppRegion): McpAppSession {
        byKey[key]?.let { existing ->
            if (existing.app == app && !existing.destroyed) return existing
            dispose(existing)
        }
        return McpAppSession(key, app, this).also { byKey[key] = it }
    }

    /** The card's slot is on screen: draw its view and start loading. */
    internal fun show(s: McpAppSession) {
        if (byKey[s.key] !== s || s.destroyed) return
        if (s !in live) live += s
        s.start()
        trim()
    }

    private fun trim() {
        while (live.size > MAX_LIVE_APPS) {
            val victim = live.filter { it.key != flyingKey && it.slot == null }.minByOrNull { it.placedAt } ?: return
            dispose(victim)
        }
    }

    private fun dispose(s: McpAppSession) {
        live.remove(s)
        if (byKey[s.key] === s) byKey.remove(s.key)
        s.destroy()
    }

    internal fun destroyAll() {
        byKey.values.toList().forEach { it.destroy() }
        byKey.clear()
        live.clear()
        expandedKey = null
        flyingKey = null
    }

    internal fun expand(key: String) {
        val s = byKey[key] ?: return
        if (flyingKey != null && flyingKey != key) return
        if (expandedKey == key) return
        expandedKey = key
        flyingKey = key
        view?.let { Haptics.perform(it, Haptics.Kind.Tap) }
        s.displayModeChanged()
        scope.launch {
            if (reducedMotion) progress.snapTo(1f) else progress.animateTo(1f, EXPAND_SPRING)
        }
    }

    internal fun collapse() {
        val key = expandedKey ?: return
        expandedKey = null
        byKey[key]?.displayModeChanged()
        scope.launch {
            // An expand that interrupts this cancels it here, so the box stays out of its slot.
            if (reducedMotion) progress.snapTo(0f) else progress.animateTo(0f, EXPAND_SPRING)
            if (expandedKey == null) flyingKey = null
        }
    }

    // MARK: Geometry (root coordinates, px)

    internal fun layerRect(): Rect = Rect(layerOrigin, layerSize.toSize())

    internal fun sheetRect(): Rect {
        val layer = layerRect()
        return Rect(layer.left, layer.top + SHEET_TOP_DP * density, layer.right, layer.bottom)
    }

    /** Where the app view rests when expanded: the sheet between its header and its foot. */
    internal fun sheetWebRect(): Rect {
        val r = sheetRect()
        val top = r.top + sheetHeaderPx
        return Rect(r.left, top, r.right, max(top, r.bottom - sheetFootPx))
    }

    internal fun webRect(s: McpAppSession): Rect? {
        if (s.key != flyingKey) return s.slot
        val to = sheetWebRect()
        return lerpRect(s.slot ?: s.lastSlot ?: to, to, progress.value)
    }

    internal fun clipRect(s: McpAppSession): Rect {
        val layer = layerRect()
        val feed = feedRect ?: layer
        return if (s.key == flyingKey) lerpRect(feed, layer, progress.value.coerceIn(0f, 1f)) else feed
    }

    internal fun chromeRect(s: McpAppSession): Rect {
        val to = sheetRect()
        return lerpRect(s.slot ?: s.lastSlot ?: to, to, progress.value)
    }

    // MARK: Connector names

    /** The connector's display name ("Linear") from the runtime's connector list, or a tidy form of its id. */
    internal suspend fun connectorName(id: String): String {
        if (names == null) {
            val r = backend.runtimeJson("GET", "/api/v1/mcp/connectors")
            names = ((r as? RuntimeCall.Ok)?.body as? JsonObject)?.arr("connectors")
                ?.mapNotNull { e ->
                    val o = e as? JsonObject ?: return@mapNotNull null
                    val cid = o.text("id") ?: return@mapNotNull null
                    cid to (o.str("name")?.takeIf { it.isNotBlank() } ?: cid)
                }
                ?.toMap()
                ?: emptyMap()
        }
        return names?.get(id) ?: prettyServerName(id)
    }
}

internal fun prettyServerName(id: String): String =
    id.substringAfterLast(':').replace('-', ' ').replace('_', ' ').trim().ifEmpty { id }
        .replaceFirstChar { if (it.isLowerCase()) it.titlecase(Locale.getDefault()) else it.toString() }

internal fun lerpRect(a: Rect, b: Rect, t: Float): Rect = Rect(
    a.left + (b.left - a.left) * t,
    a.top + (b.top - a.top) * t,
    a.right + (b.right - a.right) * t,
    a.bottom + (b.bottom - a.bottom) * t,
)

/** Measures the content at exactly [rect]'s size and places it at [rect]'s corner; the node itself fills its constraints. */
private fun Modifier.placeRect(rect: () -> Rect): Modifier = layout { measurable, constraints ->
    val r = rect()
    val w = r.width.roundToInt().coerceAtLeast(0)
    val h = r.height.roundToInt().coerceAtLeast(0)
    val placeable = measurable.measure(Constraints.fixed(w, h))
    val outW = if (constraints.hasBoundedWidth) constraints.maxWidth else w
    val outH = if (constraints.hasBoundedHeight) constraints.maxHeight else h
    layout(outW, outH) { placeable.place(r.left.roundToInt(), r.top.roundToInt()) }
}

// MARK: - Overlay (the app views, the dim and the sheet)

@Composable
private fun BoxScope.McpAppOverlay(host: McpAppHost) {
    val flying = host.flyingKey
    for (s in host.live) {
        key(s.key, s.generation) {
            val out = s.key == flying
            Box(
                Modifier
                    .zIndex(if (out) 3f else 0.5f)
                    .matchParentSize()
                    .placeRect { host.clipRect(s).translate(-host.layerOrigin) }
                    .clipToBounds(),
            ) {
                AndroidView(
                    factory = { ctx -> s.webViewFor(ctx) },
                    modifier = Modifier
                        .placeRect {
                            val r = host.webRect(s)
                            if (r == null) Rect.Zero else r.translate(-host.clipRect(s).topLeft)
                        }
                        .testTag("answerAppWeb"),
                    update = { w ->
                        val shown = s.status == AppStatus.Ready && (s.slot != null || s.key == host.flyingKey)
                        w.visibility = if (shown) View.VISIBLE else View.INVISIBLE
                    },
                    // The session owns the WebView: leaving composition only detaches it, never destroys it.
                    onRelease = { w -> (w.parent as? ViewGroup)?.removeView(w) },
                )
            }
        }
    }
    if (flying != null) {
        Box(
            Modifier
                .zIndex(1f)
                .matchParentSize()
                .graphicsLayer { alpha = host.progress.value.coerceIn(0f, 1f) }
                .background(Color.Black.copy(alpha = 0.32f))
                .pointerInput(host) { detectTapGestures(onTap = { host.collapse() }) }
                .testTag("answerAppDim"),
        )
        host.live.firstOrNull { it.key == flying }?.let { s ->
            McpAppSheetChrome(host, s, Modifier.zIndex(2f).matchParentSize())
        }
    }
}

/** The sheet behind the flying app: grabber, title row with Close, the Allow ask and the card's foot. */
@Composable
private fun McpAppSheetChrome(host: McpAppHost, s: McpAppSession, modifier: Modifier) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(topStart = 16.dp, topEnd = 16.dp)
    val name by produceState(prettyServerName(s.app.serverId), host, s.app.serverId) { value = host.connectorName(s.app.serverId) }
    val scope = rememberCoroutineScope()
    Box(
        modifier
            .placeRect { host.chromeRect(s).translate(-host.layerOrigin) }
            .graphicsLayer { alpha = host.progress.value.coerceIn(0f, 1f) }
            .clip(shape)
            .background(c.bgPrimary)
            // Taps on the sheet itself never reach the dim (which collapses).
            .pointerInput(Unit) { detectTapGestures { } }
            .testTag("answerAppSheet"),
    ) {
        // Laid out at the sheet's full size, clipped by the flying box: no reflow while it grows.
        Column(Modifier.placeRect { val r = host.sheetRect(); Rect(0f, 0f, r.width, r.height) }) {
            Column(Modifier.fillMaxWidth().onSizeChanged { host.sheetHeaderPx = it.height.toFloat() }) {
                Box(Modifier.fillMaxWidth().padding(top = 8.dp, bottom = 6.dp), contentAlignment = Alignment.Center) {
                    Box(Modifier.size(width = 36.dp, height = 4.dp).clip(CircleShape).background(c.borderSubtle))
                }
                Row(
                    Modifier.fillMaxWidth().background(c.fillNeutral).padding(start = 16.dp, end = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    if (s.app.serverId == RUNTIMES_CONNECTOR) {
                        // First party: the runtime's logo and name, no "· MCP App" line, no line under the header.
                        Row(Modifier.weight(1f).padding(vertical = 10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            s.app.logoKey?.let { VendorBotMark(it, s.app.avatarChoice, s.app.runtimeId ?: it, 22.dp) }
                            Text(s.app.title, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        }
                    } else Column(Modifier.weight(1f).padding(vertical = 10.dp)) {
                        Text(s.app.title, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Text("$name · MCP App", color = c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                    Box(
                        Modifier
                            .size(44.dp)
                            .clip(CircleShape)
                            .clickable(role = Role.Button) { host.collapse() }
                            .semantics { contentDescription = "Close ${s.app.title}" }
                            .testTag("answerAppClose"),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(painterResource(DesignR.drawable.ph_x), contentDescription = null, tint = c.textSecondary, modifier = Modifier.size(14.dp))
                    }
                }
            }
            Spacer(Modifier.weight(1f))
            Column(
                Modifier
                    .fillMaxWidth()
                    .onSizeChanged { host.sheetFootPx = it.height.toFloat() }
                    .padding(horizontal = 16.dp, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                s.foot.ask?.let { AppAllowAsk(it, s.foot) }
                AnswerCardFoot(s.extras, s.foot, host, s.key, host.backend, scope)
            }
        }
    }
}

// MARK: - Card side (inside the answer card)

/** The card's tail (web AnswerCardTail): the app region, an open Allow ask, then the answer line and up to 4 buttons. */
@Composable
internal fun AnswerCardTail(extras: AnswerExtras, cardKey: String, backend: ChatBackend) {
    val host = LocalMcpAppHost.current
    val app = extras.app
    val session = if (app != null && host != null) remember(host, cardKey, app) { host.session(cardKey, app) } else null
    if (session != null && host != null) {
        SideEffect { session.extras = extras }
        DisposableEffect(host, session) {
            host.show(session)
            onDispose { session.unplace() }
        }
    }
    val localFoot = remember(cardKey) { CardFootState() }
    val foot = session?.foot ?: localFoot
    val scope = rememberCoroutineScope()
    var folded by remember(cardKey) { mutableStateOf(false) }
    val canFold = host?.expandedKey != cardKey && foot.ask == null
    if (app != null && canFold) {
        androidx.compose.material3.TextButton(onClick = { folded = !folded }) {
            Text(if (folded) "Show inline app" else "Collapse inline app")
        }
    }
    if (app != null && (!canFold || !folded)) AnswerAppRegionView(app, session, host, cardKey)
    else if (folded && session != null) SideEffect { session.unplace() }
    // While the app is in the sheet the ask shows there (the card sits behind the dim).
    if (host?.expandedKey != cardKey) foot.ask?.let { AppAllowAsk(it, foot) }
    AnswerCardFoot(extras, foot, host, cardKey, backend, scope)
}

/** The app region's header and the slot the session's WebView is placed over. */
@Composable
private fun AnswerAppRegionView(app: AnswerAppRegion, session: McpAppSession?, host: McpAppHost?, cardKey: String) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(10.dp)
    val name by produceState(prettyServerName(app.serverId), host, app.serverId) { host?.let { value = it.connectorName(app.serverId) } }
    val firstParty = app.serverId == RUNTIMES_CONNECTOR
    Column(Modifier.fillMaxWidth().clip(shape).then(if (firstParty) Modifier else Modifier.border(1.dp, c.borderSubtle, shape)).testTag("answerAppRegion")) {
        Row(
            Modifier.fillMaxWidth().background(c.fillNeutral).padding(start = 12.dp, end = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (firstParty) {
                Row(Modifier.weight(1f).padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    app.logoKey?.let { VendorBotMark(it, app.avatarChoice, app.runtimeId ?: it, 20.dp) }
                    Text(app.title, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            } else Column(Modifier.weight(1f).padding(vertical = 8.dp)) {
                Text(app.title, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text("$name · MCP App", color = c.textSecondary, fontSize = 11.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            if (session != null && host != null) {
                Box(
                    Modifier
                        .size(44.dp)
                        .clip(CircleShape)
                        .clickable(role = Role.Button) { host.expand(cardKey) }
                        .semantics { contentDescription = "Expand ${app.title}" }
                        .testTag("answerAppExpand"),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(painterResource(DesignR.drawable.ph_arrows_out), contentDescription = null, tint = c.textSecondary, modifier = Modifier.size(14.dp))
                }
            }
        }
        Box(
            Modifier
                .fillMaxWidth()
                .height(AnswerContract.appHeight(app).dp)
                .background(c.bgPrimary)
                .onGloballyPositioned { coords -> session?.place(Rect(coords.positionInRoot(), coords.size.toSize())) }
                .testTag("answerAppSlot"),
            contentAlignment = Alignment.Center,
        ) {
            val status = session?.status
            when {
                session == null -> Text("Open this in a chat to use ${app.title}.", color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.padding(16.dp))
                // The box is in the sheet; its slot waits empty for it to fly back.
                host?.flyingKey == cardKey -> Unit
                status is AppStatus.Failed -> Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.padding(16.dp)) {
                    Text(status.message, color = c.textSecondary, fontSize = 13.sp)
                    CapsuleButton("Try again", label = "Load ${app.title} again") { session?.retry() }
                }
                status != AppStatus.Ready -> Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 1.5.dp, color = c.textSecondary)
                    Text("Loading ${app.title}…", color = c.textSecondary, fontSize = 13.sp)
                }
            }
        }
    }
}

/**
 * The Allow strip (web card Allow, iOS AnswerAllowStrip): "Allow Linear to apply changes?", what runs, Not now / Allow.
 * Not the agent's PermissionAskCard: that one answers a session permission request and offers "Always"; every
 * card write asks (CONTRACT §1).
 */
@Composable
internal fun AppAllowAsk(ask: AllowAsk, foot: CardFootState) {
    val c = AllternitTheme.colors
    Column(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(14.dp))
            .background(c.fillNeutral)
            .semantics { liveRegion = LiveRegionMode.Polite }
            .padding(horizontal = 12.dp, vertical = 10.dp)
            .testTag("answerAllow"),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Text(ask.title, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
        ask.detail?.let {
            if (ask.isApproval) Text(it, color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.heightIn(max = 240.dp).verticalScroll(rememberScrollState()))
            else Text(it, color = c.textSecondary, fontSize = 12.sp, fontFamily = FontFamily.Monospace, maxLines = 4, overflow = TextOverflow.Ellipsis)
        }
        Row(Modifier.align(Alignment.End), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            CapsuleButton("Not now", label = "Not now: ${ask.title}") { foot.answer(ask, false) }
            CapsuleButton(ask.allowLabel, primary = true, label = "${ask.allowLabel}: ${ask.title}") { foot.answer(ask, true) }
        }
    }
}

/** The answer line (or the last press's result) and the buttons, primary last. */
@Composable
private fun AnswerCardFoot(extras: AnswerExtras, foot: CardFootState, host: McpAppHost?, cardKey: String, backend: ChatBackend, scope: CoroutineScope) {
    val c = AllternitTheme.colors
    // No inbox item behind a chat answer: its inbox buttons are left out while the host has no inbox hook (iOS too).
    val onInbox = host?.inboxHook(cardKey)
    val buttons = remember(extras.actions, onInbox != null, extras.app != null) {
        AnswerContract.footButtons(extras.actions).filter { (a, _) ->
            a.kind != "inbox" || onInbox != null || (a.role == "open" && extras.app != null && host != null)
        }
    }
    val result = foot.result
    val line = result?.note ?: extras.answerLine
    if (line == null && buttons.isEmpty()) return
    Column(Modifier.fillMaxWidth().testTag("answerCardFoot"), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        if (line != null) {
            Text(
                line,
                color = if (result?.stage == FootStage.Failed) AllternitStatic.StatusError else c.textSecondary,
                fontSize = 13.sp,
                lineHeight = 18.sp,
                modifier = if (result != null) Modifier.semantics { liveRegion = LiveRegionMode.Polite } else Modifier,
            )
        }
        if (buttons.isNotEmpty()) {
            FlowRow(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp, Alignment.End),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                buttons.forEach { (action, primary) ->
                    val opens = action.role == "open" && extras.app != null && host != null
                    val unavailable = !opens && action.kind == "reply" && host?.onReply == null
                    val done = result?.stage == FootStage.Done && result?.id == action.id
                    val running = result?.stage == FootStage.Running
                    CapsuleButton(
                        action.label,
                        primary = primary,
                        enabled = !unavailable && !done && !(running && action.kind == "mutation") && foot.ask == null,
                        label = action.label,
                    ) {
                        when {
                            opens -> host?.expand(cardKey)
                            action.kind == "reply" -> host?.onReply?.invoke(action.label)
                            action.kind == "inbox" -> onInbox?.invoke(action)
                            action.kind == "mutation" -> (host?.scope ?: scope).launch { runAnswerMutation(action, foot, host, backend, cardKey) }
                        }
                    }
                }
            }
        }
    }
}

// MARK: - Foot state, Allow and the card's writes

internal enum class FootStage { Running, Done, Failed }

internal data class FootResult(val id: String, val stage: FootStage, val note: String)

/** One open Allow: shown with [AppAllowAsk]; [deferred] is the answer. */
internal class AllowAsk(
    val title: String,
    val detail: String?,
    val deferred: CompletableDeferred<Boolean>,
    val allowLabel: String = "Allow",
    /** A vendor bot's approval: the detail reads in full, as plain text (never HTML, never clamped). */
    val isApproval: Boolean = false,
)

/** A card's pending Allow and last result. Shared by the card and the sheet, so both show the same ask. */
internal class CardFootState {
    var ask by mutableStateOf<AllowAsk?>(null)
        private set
    var result by mutableStateOf<FootResult?>(null)

    /** Shows Allow and waits. One at a time: a second request while one is open is declined. */
    suspend fun confirm(title: String, detail: String?, allowLabel: String = "Allow", isApproval: Boolean = false): Boolean {
        if (ask != null) return false
        val a = AllowAsk(title, detail, CompletableDeferred(), allowLabel, isApproval)
        ask = a
        return try {
            a.deferred.await()
        } finally {
            if (ask === a) ask = null
        }
    }

    fun answer(a: AllowAsk, approved: Boolean) {
        a.deferred.complete(approved)
    }

    fun cancel() {
        ask?.deferred?.complete(false)
    }
}

internal fun argsPreview(args: JsonObject): String {
    val full = args.toString()
    return if (full.length > 300) "${full.take(300)}… (${full.length - 300} more characters)" else full
}

/** A `mutation` button: Allow first, then the host's approve path or the connector's tool through the runtime. */
internal suspend fun runAnswerMutation(action: AnswerAction, foot: CardFootState, host: McpAppHost?, backend: ChatBackend, cardKey: String) {
    val serverId = action.serverId ?: return
    val tool = action.tool ?: return
    if (foot.ask != null || foot.result?.stage == FootStage.Running) return
    val approve = host?.approveHook(cardKey)
    // A staged write (the runtime set its contentHash) only runs through the inbox approve path, pinned by that hash.
    if (action.contentHash != null && approve == null) {
        foot.result = FootResult(action.id, FootStage.Failed, "This one waits in your Inbox. Approve it there.")
        return
    }
    val name = host?.connectorName(serverId) ?: prettyServerName(serverId)
    val args = action.args ?: JsonObject(emptyMap())
    if (!foot.confirm("Allow $name to ${action.label.lowercase(Locale.getDefault())}?", "$tool ${argsPreview(args)}")) return
    foot.result = FootResult(action.id, FootStage.Running, "${action.label}…")
    foot.result = try {
        var answerLine: String? = null
        if (approve != null) {
            answerLine = approve(action)
        } else {
            val out = McpAppCalls.bridge(backend, serverId, "tools/call", buildJsonObject { put("name", tool); put("arguments", args) })
            McpAppCalls.toolError(out, name)?.let { throw BridgeError(BridgeError.DENIED, it) }
        }
        host?.view?.let { Haptics.perform(it, Haptics.Kind.Success) }
        FootResult(action.id, FootStage.Done, answerLine?.takeIf { it.isNotBlank() }?.take(240) ?: "Done in $name.")
    } catch (e: CancellationException) {
        throw e
    } catch (e: Exception) {
        FootResult(action.id, FootStage.Failed, e.message?.takeIf { it.isNotBlank() }?.take(200) ?: "That didn't go through. Try again.")
    }
}

/** A JSON-RPC error for the View. */
internal class BridgeError(val code: Int, message: String) : Exception(message) {
    companion object {
        const val DENIED = -32000
        const val METHOD_NOT_FOUND = -32601
        const val INVALID_PARAMS = -32602
        const val INTERNAL = -32603
    }
}

/** The runtime's MCP Apps bridge (`POST /api/mcp/apps`, allternit-api mcp_apps.rs): the same five actions the web frame uses. */
internal object McpAppCalls {
    const val BRIDGE_PATH = "/api/mcp/apps"

    suspend fun bridge(backend: ChatBackend, connectorId: String, action: String, params: JsonObject?): JsonElement {
        if (connectorId == DELIVERY_CONNECTOR) return com.allternit.feature.delivery.DeliverySession.call(action, params)
        val body = buildJsonObject {
            put("action", action)
            put("connectorId", connectorId)
            if (params != null) put("params", params)
        }.toString()
        return when (val r = backend.runtimeJson("POST", BRIDGE_PATH, body)) {
            is RuntimeCall.Ok -> r.body
            RuntimeCall.NoComputer -> throw BridgeError(BridgeError.DENIED, "Connect a computer to use this app.")
            is RuntimeCall.Http -> throw BridgeError(BridgeError.DENIED, r.message?.takeIf { it.isNotBlank() } ?: "The app's server answered ${r.status}.")
            is RuntimeCall.Failed -> throw BridgeError(BridgeError.DENIED, r.message)
        }
    }

    /** The text of an `isError` tool result, or null when the call went through. */
    fun toolError(out: JsonElement, appName: String): String? {
        val o = out as? JsonObject ?: return null
        if (o.bool("isError") != true) return null
        return o.arr("content").firstNotNullOfOrNull { (it as? JsonObject)?.takeIf { b -> b.str("type") == "text" }?.str("text") }?.take(200)
            ?: "$appName said no."
    }
}

// MARK: - The app document (CSP first, then the bridge shim, then the app)

internal object McpAppDocument {
    const val APP_MIME = "text/html;profile=mcp-app"
    private const val SKYBRIDGE_MIME = "text/html+skybridge"
    private const val MAX_HTML_CHARS = 2 * 1024 * 1024

    /**
     * Runs before any app markup. The app's transport posts to `window.parent`, which is the page itself in a
     * top-level WebView: its `postMessage` goes to the host bridge instead, and the host answers through the real
     * `postMessage`, so the app sees `event.source === window.parent` as the protocol requires.
     */
    private const val SHIM =
        "(function(){var h=window.$JS_INTERFACE;if(!h)return;var real=window.postMessage.bind(window);" +
            "Object.defineProperty(window,'$JS_DELIVER',{value:function(s){try{real(JSON.parse(s),'*')}catch(e){}}});" +
            "window.postMessage=function(m){try{h.post(JSON.stringify(m))}catch(e){}};})();"

    /** The app's HTML and its `_meta.ui.csp` from a `resources/read` result (allternit-api html_of_resource). */
    fun htmlOf(read: JsonElement): Pair<String, JsonObject?>? {
        val result = read as? JsonObject ?: return null
        val item = result.arr("contents").mapNotNull { it as? JsonObject }
            .firstOrNull { it.str("mimeType") in setOf(APP_MIME, "text/html", SKYBRIDGE_MIME) } ?: return null
        val html = item.str("text")
            ?: item.str("blob")?.let { b -> runCatching { String(java.util.Base64.getMimeDecoder().decode(b), Charsets.UTF_8) }.getOrNull() }
            ?: return null
        if (html.isBlank() || html.length > MAX_HTML_CHARS) return null
        val ui = listOfNotNull(item.obj("_meta"), result.obj("_meta")).firstNotNullOfOrNull { it.obj("ui") ?: it.obj("io.modelcontextprotocol/ui") }
        return html to ui?.obj("csp")
    }

    /**
     * allternit-api build_csp: nothing beyond what the resource declared. Stricter on Android: no frames and no
     * base-uri at all, because the host bridge is a JavaScript interface that every frame of the WebView would see.
     */
    fun csp(csp: JsonObject?): String {
        fun list(camel: String, snake: String): List<String> =
            ((csp?.get(camel) ?: csp?.get(snake)) as? JsonArray).orEmpty()
                .mapNotNull { (it as? JsonPrimitive)?.takeIf { p -> p.isString }?.content?.trim() }
                .filter(::isPlainOrigin)
                .take(50)
        val connect = list("connectDomains", "connect_domains")
        val resources = list("resourceDomains", "resource_domains")
        fun plus(base: String, extra: List<String>) = if (extra.isEmpty()) base else "$base ${extra.joinToString(" ")}"
        fun orNone(l: List<String>) = if (l.isEmpty()) "'none'" else l.joinToString(" ")
        return listOf(
            "default-src 'none'",
            "script-src ${plus("'unsafe-inline'", resources)}",
            "style-src ${plus("'unsafe-inline'", resources)}",
            "img-src ${plus("data:", resources)}",
            "font-src ${orNone(resources)}",
            "media-src ${plus("data:", resources)}",
            "connect-src ${orNone(connect)}",
            "frame-src 'none'",
            "base-uri 'none'",
            "object-src 'none'",
            "form-action 'none'",
        ).joinToString("; ")
    }

    /** allternit-api is_plain_origin: `[scheme://]host[:port][/path]`, optional leading `*.`; nothing that adds directives. */
    fun isPlainOrigin(entry: String): Boolean {
        if (entry.isEmpty() || entry.length > 255) return false
        val scheme = listOf("https://", "http://", "wss://", "ws://").firstOrNull { entry.startsWith(it) }
        val rest = if (scheme != null) entry.removePrefix(scheme) else entry
        if (!rest.all { (it.code < 128 && it.isLetterOrDigit()) || it in ".-_:/*" }) return false
        val hostPort = rest.substringBefore('/')
        val hostPart = hostPort.substringBefore(':')
        val port = if (':' in hostPort) hostPort.substringAfter(':') else null
        if (port != null && port != "*" && (port.isEmpty() || !port.all { it in '0'..'9' })) return false
        val host = hostPart.removePrefix("*.")
        return host.isNotEmpty() &&
            '*' !in host &&
            !host.startsWith('.') &&
            !host.startsWith('-') &&
            host.any { it.code < 128 && it.isLetterOrDigit() }
    }

    fun build(html: String, declared: JsonObject?, trustedDelivery: Boolean = false): String =
        "<!doctype html><meta http-equiv=\"Content-Security-Policy\" content=\"${(csp(declared) + if (trustedDelivery) "; worker-src blob:" else "").replace("&", "&amp;").replace("\"", "&quot;")}\">" +
            "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">" +
            "<script>$SHIM</script>$html"
}

// MARK: - Session: one card's WebView and the host side of the MCP App protocol

internal sealed interface AppStatus {
    data object Loading : AppStatus
    data object Ready : AppStatus
    data class Failed(val message: String) : AppStatus
}

/**
 * The card's WebView. Collapsed, a vertical drag the page can't scroll that way (`canScrollVertically`) goes to the
 * chat list (the host's feedDrag/feedFling) and the page gets a cancel, so a card app never traps the chat's scroll.
 * Horizontal drags, taps and drags the page can scroll stay with the app; expanded, the app keeps every gesture.
 * Raw coordinates: the view moves with its slot while the list scrolls.
 */
@SuppressLint("ViewConstructor")
private class AppWebView(context: Context, private val outOfSlot: () -> Boolean, private val host: McpAppHost) : WebView(context) {
    private val slop = ViewConfiguration.get(context).scaledTouchSlop
    private var downX = 0f
    private var downY = 0f
    private var lastY = 0f
    /** 0 = not decided yet, 1 = the app's gesture, 2 = the chat list's gesture. */
    private var mode = 0
    private var tracker: VelocityTracker? = null

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean {
        if (outOfSlot() || host.feedDrag == null) {
            mode = 0
            return super.onTouchEvent(event)
        }
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                downX = event.rawX
                downY = event.rawY
                lastY = event.rawY
                mode = 0
                tracker?.recycle()
                tracker = VelocityTracker.obtain()
                track(event)
            }
            MotionEvent.ACTION_MOVE -> {
                track(event)
                if (mode == 0) {
                    val dx = event.rawX - downX
                    val dy = event.rawY - downY
                    if (abs(dy) > slop && abs(dy) > abs(dx)) {
                        // Finger up (dy < 0) reads further down the page: direction 1.
                        mode = if (canScrollVertically(if (dy < 0f) 1 else -1)) 1 else 2
                        if (mode == 2) {
                            val cancel = MotionEvent.obtain(event)
                            cancel.action = MotionEvent.ACTION_CANCEL
                            super.onTouchEvent(cancel)
                            cancel.recycle()
                            lastY = event.rawY
                        }
                    } else if (abs(dx) > slop) {
                        mode = 1
                    }
                }
                if (mode == 2) {
                    host.feedDrag?.invoke(lastY - event.rawY)
                    lastY = event.rawY
                    return true
                }
            }
            MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                track(event)
                val handOff = mode == 2
                mode = 0
                if (handOff) {
                    val t = tracker
                    t?.computeCurrentVelocity(1000)
                    val velocity = -(t?.yVelocity ?: 0f)
                    t?.recycle()
                    tracker = null
                    if (event.actionMasked == MotionEvent.ACTION_UP) host.feedFling?.invoke(velocity)
                    return true
                }
                tracker?.recycle()
                tracker = null
            }
        }
        return super.onTouchEvent(event)
    }

    private fun track(event: MotionEvent) {
        val t = tracker ?: return
        val raw = MotionEvent.obtain(event)
        raw.setLocation(event.rawX, event.rawY)
        t.addMovement(raw)
        raw.recycle()
    }
}

/** The JavaScript interface; held weakly so a leaked WebView never keeps the session alive. */
private class McpAppJsBridge(session: McpAppSession) {
    private val ref = WeakReference(session)

    @JavascriptInterface
    fun post(json: String) {
        if (json.length > MAX_VIEW_MESSAGE_CHARS) return
        ref.get()?.fromView(json)
    }
}

internal class McpAppSession(val key: String, val app: AnswerAppRegion, private val host: McpAppHost) {
    val foot = CardFootState()
    var extras by mutableStateOf(AnswerExtras(app = app))
    var status by mutableStateOf<AppStatus>(AppStatus.Loading)
        private set
    /** The card's slot in root px; null while the card is not on screen. */
    var slot by mutableStateOf<Rect?>(null)
        private set
    var lastSlot: Rect? = null
        private set
    var placedAt = 0L
        private set
    /** Bumped when the WebView has to be replaced (its renderer died); the overlay keys its AndroidView on it. */
    var generation by mutableIntStateOf(0)
        private set
    var destroyed = false
        private set

    private var web: WebView? = null
    private var doc: String? = null
    private var started = false
    private var initialized = false
    private var deliveryLocationGeneration = 0L
    private var tools: List<JsonObject>? = null
    private var loadJob: Job? = null
    private var initTimeout: Job? = null

    fun place(rect: Rect) {
        val wasHidden = slot == null
        if (rect != slot) slot = rect
        // Tell the card it is back in view: the Live window starts fetching frames again.
        if (wasHidden && app.serverId == RUNTIMES_CONNECTOR && initialized) displayModeChanged()
        lastSlot = rect
        placedAt = SystemClock.uptimeMillis()
    }

    fun unplace() {
        val wasShown = slot != null
        slot = null
        if (wasShown && app.serverId == RUNTIMES_CONNECTOR && initialized) displayModeChanged()
    }

    fun start() {
        if (started || destroyed) return
        started = true
        loadJob = host.scope.launch { load() }
    }

    fun retry() {
        if (destroyed) return
        loadJob?.cancel()
        initTimeout?.cancel()
        initialized = false
        started = false
        doc = null
        status = AppStatus.Loading
        start()
    }

    private suspend fun load() {
        try {
            val read = McpAppCalls.bridge(host.backend, app.serverId, "resources/read", buildJsonObject { put("uri", app.resourceUri) })
            val (html, csp) = McpAppDocument.htmlOf(read) ?: run {
                status = AppStatus.Failed("This app has no view to show.")
                return
            }
            doc = McpAppDocument.build(html, csp, trustedDelivery = isDelivery)
            web?.let(::loadDoc)
            initTimeout = host.scope.launch {
                delay(VIEW_INIT_TIMEOUT_MS)
                if (!initialized && !destroyed) status = AppStatus.Failed("${app.title} didn't start.")
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            Log.d(TAG, "answer app did not load", e)
            status = AppStatus.Failed("${app.title} could not be loaded.")
        }
    }

    /** The first-party delivery crew app, by connector and resource (see [DELIVERY_CONNECTOR]). */
    private val isDelivery: Boolean
        get() = app.serverId == DELIVERY_CONNECTOR && app.resourceUri == com.allternit.feature.delivery.DeliveryTracking.APP_RESOURCE_URI

    private fun loadDoc(w: WebView) {
        val d = doc ?: return
        w.loadDataWithBaseURL(if (isDelivery) DELIVERY_ORIGIN else null, d, "text/html", "utf-8", null)
    }

    /** The one WebView of this card, made on first use and handed back (detached) on every later call. */
    @SuppressLint("SetJavaScriptEnabled", "JavascriptInterface")
    fun webViewFor(context: Context): WebView {
        web?.let { w ->
            (w.parent as? ViewGroup)?.removeView(w)
            return w
        }
        val w: WebView = AppWebView(context, outOfSlot = { host.flyingKey == key }, host = host)
        w.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = false
            allowFileAccess = false
            allowContentAccess = false
            setSupportMultipleWindows(false)
            javaScriptCanOpenWindowsAutomatically = false
            mediaPlaybackRequiresUserGesture = true
            // Contract 16: geolocation for the first-party delivery app only, after the Android permission (chrome client below).
            setGeolocationEnabled(isDelivery)
            mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
            builtInZoomControls = false
            displayZoomControls = false
        }
        w.setBackgroundColor(android.graphics.Color.TRANSPARENT)
        w.webViewClient = object : WebViewClient() {
            // The document is the only page this view shows; links go through ui/open-link (and Allow).
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean = true

            // A dead renderer must not take the app down: drop this view, the slot offers Try again.
            override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
                rendererGone(view)
                return true
            }
        }
        if (isDelivery) {
            w.webChromeClient = object : WebChromeClient() {
                override fun onGeolocationPermissionsShowPrompt(origin: String, callback: GeolocationPermissions.Callback) {
                    // Only the delivery document's own origin, and only with the runtime permission; never remembered here.
                    if (origin.trimEnd('/') != DELIVERY_ORIGIN.trimEnd('/')) return callback.invoke(origin, false, false)
                    val ask = host.requestLocation ?: return callback.invoke(origin, false, false)
                    ask { granted -> callback.invoke(origin, granted, false) }
                }
            }
        }
        w.addJavascriptInterface(McpAppJsBridge(this), JS_INTERFACE)
        web = w
        loadDoc(w)
        return w
    }

    private fun rendererGone(view: WebView) {
        (view.parent as? ViewGroup)?.removeView(view)
        view.destroy()
        if (web === view) web = null
        initialized = false
        initTimeout?.cancel()
        status = AppStatus.Failed("${app.title} stopped.")
        generation += 1
    }

    /** This card's slot in [AppModelContextStore] (the session key is unique per card). */
    private val contextKey: String get() = "$key|${app.serverId}|${app.resourceUri}"

    fun destroy() {
        if (destroyed) return
        destroyed = true
        if (isDelivery) host.context?.let { com.allternit.feature.delivery.DeliveryTracking.stop(it) }
        AppModelContextStore.clear(contextKey)
        foot.cancel()
        loadJob?.cancel()
        initTimeout?.cancel()
        web?.let { w ->
            (w.parent as? ViewGroup)?.removeView(w)
            w.removeJavascriptInterface(JS_INTERFACE)
            w.destroy()
        }
        web = null
    }

    /** Tells the View its display mode and size changed (expand / collapse). */
    fun displayModeChanged() {
        notifyView("ui/notifications/host-context-changed", hostContext())
    }

    // MARK: View -> host

    /** Called on the WebView's JavaBridge thread; handled on the layer's main scope. */
    fun fromView(raw: String) {
        if (destroyed) return
        host.scope.launch { handle(raw) }
    }

    private suspend fun handle(raw: String) {
        if (destroyed) return
        val msg = runCatching { ApiJson.default.parseToJsonElement(raw) as? JsonObject }.getOrNull() ?: return
        // Responses (no method) would answer host requests; the host sends none, so they are dropped.
        val method = msg.str("method") ?: return
        val params = msg.obj("params") ?: JsonObject(emptyMap())
        val id = msg["id"]?.takeIf { it !is JsonNull }
        if (id == null) {
            notification(method, params)
            return
        }
        val reply = try {
            val result = request(method, params)
            buildJsonObject {
                put("jsonrpc", "2.0")
                put("id", id)
                put("result", result)
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: BridgeError) {
            errorReply(id, e.code, e.message ?: "Error")
        } catch (e: Exception) {
            Log.d(TAG, "MCP App request failed: $method", e)
            errorReply(id, BridgeError.INTERNAL, "Internal error")
        }
        deliver(reply)
    }

    private fun errorReply(id: JsonElement, code: Int, message: String) = buildJsonObject {
        put("jsonrpc", "2.0")
        put("id", id)
        put("error", buildJsonObject {
            put("code", code)
            put("message", message)
        })
    }

    private fun notification(method: String, params: JsonObject) {
        when (method) {
            "ui/notifications/initialized" -> {
                initialized = true
                initTimeout?.cancel()
                status = AppStatus.Ready
                notifyView("ui/notifications/tool-input", buildJsonObject { put("arguments", app.toolInput ?: JsonObject(emptyMap())) })
                sendToolResultIfReadOnly()
            }
            // The card keeps the envelope's clamped height (web: inlineHeight wins over the View's size).
            "ui/notifications/size-changed" -> Unit
            "notifications/message" -> Log.d(TAG, "[mcp-app] ${params.str("level")}: ${params["data"]}")
            else -> Unit
        }
    }

    private suspend fun request(method: String, params: JsonObject): JsonElement = when (method) {
        "ui/initialize" -> initializeResult(params)
        "ping" -> JsonObject(emptyMap())
        "tools/call" -> callTool(params)
        "tools/list", "resources/list", "resources/templates/list" ->
            McpAppCalls.bridge(host.backend, app.serverId, method, params.str("cursor")?.let { c -> buildJsonObject { put("cursor", c) } })
        "resources/read" -> {
            val uri = params.str("uri")?.takeIf { it.isNotEmpty() } ?: throw BridgeError(BridgeError.INVALID_PARAMS, "resources/read needs a uri")
            McpAppCalls.bridge(host.backend, app.serverId, method, buildJsonObject { put("uri", uri) })
        }
        "ui/message" -> sendMessage(params)
        "ui/open-link" -> openLink(params)
        "ui/request-display-mode" -> requestDisplayMode(params)
        // Replaces this app's context; the next chat turn carries it (ChatViewModel.sendToRuntime wraps the stream text).
        "ui/update-model-context" -> {
            AppModelContextStore.set(contextKey, app.title, AppModelContextStore.format(params))
            JsonObject(emptyMap())
        }
        else -> throw BridgeError(BridgeError.METHOD_NOT_FOUND, "Method not found: $method")
    }

    private fun initializeResult(params: JsonObject): JsonObject = buildJsonObject {
        val asked = params.str("protocolVersion")?.takeIf { PROTOCOL_DATE.matches(it) }
        put("protocolVersion", asked ?: LATEST_PROTOCOL_VERSION)
        put("hostInfo", buildJsonObject {
            put("name", "allternit")
            put("version", "1.0.0")
        })
        put("hostCapabilities", buildJsonObject {
            put("openLinks", JsonObject(emptyMap()))
            put("serverTools", JsonObject(emptyMap()))
            put("serverResources", JsonObject(emptyMap()))
            put("logging", JsonObject(emptyMap()))
            put("message", buildJsonObject { put("text", JsonObject(emptyMap())) })
            put("updateModelContext", buildJsonObject { put("text", JsonObject(emptyMap())) })
        })
        put("hostContext", hostContext())
    }

    fun hostContext(): JsonObject {
        val expanded = host.expandedKey == key
        val d = host.density.takeIf { it > 0f } ?: 1f
        return buildJsonObject {
            put("theme", if (host.dark) "dark" else "light")
            put("displayMode", if (expanded) "fullscreen" else "inline")
            put("availableDisplayModes", buildJsonArray {
                add("inline")
                add("fullscreen")
            })
            put("containerDimensions", buildJsonObject {
                if (expanded) {
                    val r = host.sheetWebRect()
                    put("width", (r.width / d).roundToInt())
                    put("height", (r.height / d).roundToInt())
                } else {
                    val width = (slot ?: lastSlot)?.width ?: host.layerSize.width.toFloat()
                    put("maxWidth", (width / d).roundToInt())
                    put("height", AnswerContract.appHeight(app))
                }
            })
            app.toolName?.let { name ->
                put("toolInfo", buildJsonObject {
                    put("tool", buildJsonObject {
                        put("name", name)
                        put("inputSchema", buildJsonObject { put("type", "object") })
                    })
                })
            }
            // Live window frames are fetched only while the card is in view.
            put("visible", slot != null || expanded)
            put("platform", "mobile")
            put("userAgent", "allternit-android")
            if (isDelivery) { put("nativeDeliveryLocation", true); put("deliveryLaunch", app.toolInput ?: JsonObject(emptyMap())) }
            put("locale", Locale.getDefault().toLanguageTag())
            put("timeZone", TimeZone.getDefault().id)
            put("deviceCapabilities", buildJsonObject {
                put("touch", true)
                put("hover", false)
            })
            put("safeAreaInsets", buildJsonObject {
                put("top", 0)
                put("right", 0)
                put("bottom", 0)
                put("left", 0)
            })
        }
    }

    /** Host-side gate (web gateViewToolCall): a tool the connector marks read-only runs; every other call asks Allow first. */
    private suspend fun callTool(params: JsonObject): JsonElement {
        val name = params.str("name")?.takeIf { it.isNotEmpty() } ?: throw BridgeError(BridgeError.INVALID_PARAMS, "tools/call needs a name")
        val args = params.obj("arguments") ?: JsonObject(emptyMap())
        // A local, first-party control. It is never forwarded to MCP or available to models/vendors.
        if (isDelivery && name == "delivery_location_sharing") {
            val context = host.context ?: throw BridgeError(BridgeError.DENIED, "App is closed")
            val generation = ++deliveryLocationGeneration
            val enabled = args.bool("enabled") == true
            if (!enabled) com.allternit.feature.delivery.DeliveryTracking.stop(context)
            else {
                val ws = args.str("workspace_id") ?: throw BridgeError(BridgeError.INVALID_PARAMS, "Choose a workspace")
                val route = args.str("route_id") ?: throw BridgeError(BridgeError.INVALID_PARAMS, "Choose a route")
                val stop = args.str("stop_id") ?: throw BridgeError(BridgeError.INVALID_PARAMS, "Choose an en-route stop")
                if (!foot.confirm("Share this stop's live location?", "The customer can see your position until this stop ends or you turn sharing off. Tracking may continue with the screen locked.", "Share location"))
                    throw BridgeError(BridgeError.DENIED, "Location sharing remains off")
                val ask = host.requestLocation ?: throw BridgeError(BridgeError.DENIED, "Location is unavailable")
                val granted = kotlin.coroutines.suspendCoroutine<Boolean> { continuation -> ask { continuation.resumeWith(Result.success(it)) } }
                if (!granted) throw BridgeError(BridgeError.DENIED, "Location permission is required")
                com.allternit.feature.delivery.DeliverySession.requireLocationStop(ws, route, stop)
                if (destroyed || generation != deliveryLocationGeneration) throw BridgeError(BridgeError.DENIED, "Location request was cancelled")
                com.allternit.feature.delivery.DeliveryTracking.start(context, ws, route, stop)
            }
            return buildJsonObject { put("content", JsonArray(emptyList())); put("structuredContent", buildJsonObject { put("enabled", enabled) }) }
        }
        // Annotations come from the connector's own list, never from the request. Unknown = a write.
        val tool = runCatching { toolList() }.getOrNull()?.firstOrNull { it.str("name") == name }
        val readOnly = tool?.obj("annotations")?.bool("readOnlyHint") == true
        val runtimeCard = app.serverId == RUNTIMES_CONNECTOR
        // A vendor bot's approval: the host's own confirm, drawn from the server's item; no first-party skip.
        if (runtimeCard && name == McpRespondConfirm.TOOL) return respondWithConfirm(args)
        // Live window: frames only while the card is in view; input only while it is.
        if (runtimeCard && name in WINDOW_TOOLS && slot == null) {
            if (name == "runtime_session_window_input") throw BridgeError(BridgeError.DENIED, "The card isn’t in view.")
            return buildJsonObject {
                put("content", JsonArray(emptyList()))
                put("structuredContent", buildJsonObject { put("paused", true) })
            }
        }
        // The runtime card and the Team board are Allternit's own: their buttons are the owner's click.
        if (!readOnly && !app.isFirstPartyApp()) {
            val who = host.connectorName(app.serverId)
            val approved = foot.confirm("$who wants to run “${tool?.str("title") ?: name}”", "$name ${argsPreview(args)}")
            if (!approved) throw BridgeError(BridgeError.DENIED, "The user declined this tool call")
        }
        val out = if (isDelivery) {
            // Native sender enrollment is private, never forwarded into the iframe or model.
            if (name == "delivery_bootstrap" && args.str("op") in setOf("sender_phone_save", "sender_phone_remove"))
                throw BridgeError(BridgeError.DENIED, "Open Delivery business phone setup in Allternit.")
            val approval = name == "delivery_approve_texts"
            val trustedArgs = if (approval) JsonObject(args + ("surface" to JsonPrimitive("android_sheet"))) else args
            if (approval) {
                val exact = com.allternit.feature.delivery.DeliverySession.review(args["approvals"] as? JsonArray ?: throw BridgeError(BridgeError.INVALID_PARAMS, "Missing approvals"))
                if (!foot.confirm("Send these exact delivery texts?", exact, "Send", true)) throw BridgeError(BridgeError.DENIED, "Not approved")
            }
            com.allternit.feature.delivery.DeliverySession.call("tools/call", buildJsonObject { put("name", name); put("arguments", trustedArgs) }, humanReview = approval)
        } else McpAppCalls.bridge(host.backend, app.serverId, "tools/call", buildJsonObject {
            put("name", name)
            put("arguments", args)
        })
        // Delivery crew: a stop going en_route starts the location service, done/skipped/route finish stops it.
        if (isDelivery && McpAppCalls.toolError(out, app.title) == null) {
            host.context?.let { com.allternit.feature.delivery.DeliveryTracking.onToolResult(it, name, args, out, com.allternit.feature.delivery.DeliverySession.workspace) }
        }
        return out
    }

    /** Reads the approval from the server, shows the host confirm, and only then sends the answer. */
    private suspend fun respondWithConfirm(args: JsonObject): JsonElement {
        val sessionId = args.str("runtimeSessionId") ?: app.toolInput?.str("runtimeSessionId").orEmpty()
        val approvalId = args.str("approvalId").orEmpty()
        if (sessionId.isEmpty() || approvalId.isEmpty()) throw BridgeError(BridgeError.INVALID_PARAMS, "respond needs a session and an approval.")
        val approval = runCatching { RuntimeSessionsClient(host.backend).approval(sessionId, approvalId) }.getOrNull()
        val ask = McpRespondConfirm.ask(args, approval, app.title) ?: throw BridgeError(BridgeError.DENIED, "That approval is no longer pending.")
        if (!foot.confirm(ask.question, ask.detail, ask.allowLabel, isApproval = true)) throw BridgeError(BridgeError.DENIED, "The user declined this tool call")
        return McpAppCalls.bridge(host.backend, app.serverId, "tools/call", buildJsonObject {
            put("name", McpRespondConfirm.TOOL)
            put("arguments", args)
        })
    }

    /**
     * The View shows `toolName`'s result. The host fetches it only when the connector marks that tool read-only,
     * so opening a card never writes (iOS sendToolResultIfReadOnly).
     */
    private fun sendToolResultIfReadOnly() {
        val toolName = app.toolName ?: return
        host.scope.launch {
            val tool = runCatching { toolList() }.getOrNull()?.firstOrNull { it.str("name") == toolName } ?: return@launch
            if (tool.obj("annotations")?.bool("readOnlyHint") != true) return@launch
            val result = try {
                McpAppCalls.bridge(host.backend, app.serverId, "tools/call", buildJsonObject {
                    put("name", toolName)
                    put("arguments", app.toolInput ?: JsonObject(emptyMap()))
                })
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                return@launch
            }
            (result as? JsonObject)?.let { notifyView("ui/notifications/tool-result", it) }
        }
    }

    private suspend fun toolList(): List<JsonObject> {
        tools?.let { return it }
        val out = McpAppCalls.bridge(host.backend, app.serverId, "tools/list", null)
        val list = (out as? JsonObject)?.arr("tools")?.mapNotNull { it as? JsonObject }.orEmpty()
        tools = list
        return list
    }

    /** `ui/message`: the app adds a user turn to the chat it lives in. */
    private fun sendMessage(params: JsonObject): JsonElement {
        val text = params.arr("content").mapNotNull { block ->
            when (block) {
                is JsonPrimitive -> block.takeIf { it.isString }?.content
                is JsonObject -> block.takeIf { it.str("type") == "text" }?.str("text")
                else -> null
            }
        }.filter { it.isNotBlank() }.joinToString("\n\n").trim()
        val send = host.onReply
        if (text.isEmpty() || send == null) return isError()
        send(text)
        return JsonObject(emptyMap())
    }

    /** `ui/open-link`: https only, and only after Allow. */
    private suspend fun openLink(params: JsonObject): JsonElement {
        val url = params.str("url") ?: return isError()
        val uri = runCatching { Uri.parse(url) }.getOrNull() ?: return isError()
        val linkHost = uri.host
        if (uri.scheme?.lowercase(Locale.ROOT) == "allternit") {
            // GAP 2: only the runtime card and the board may open allternit://connect and allternit://runtime-card.
            // Any other allternit:// link, from any app, is an error (the runtime card's terminal link is handled below).
            val link = if (app.isFirstPartyApp()) McpInAppLink.parse(url, host.isKnownPack) else null
            return if (link != null) openInAppLink(link) else openAllternitLink(uri)
        }
        if (uri.scheme?.lowercase(Locale.ROOT) != "https" || linkHost.isNullOrBlank()) return isError()
        if (!foot.confirm("Open $linkHost?", url.take(500))) return isError()
        val ctx = host.context ?: return isError()
        openUrl(ctx, url)
        return JsonObject(emptyMap())
    }

    private suspend fun openInAppLink(link: McpInAppLink): JsonElement = when (link) {
        is McpInAppLink.Connect -> {
            val open = host.onOpenConnect ?: return isError()
            if (host.expandedKey == key) host.collapse()
            open(link.pack)
            JsonObject(emptyMap())
        }
        is McpInAppLink.RuntimeCard -> {
            val open = host.onOpenSession ?: return isError()
            val chat = (RuntimeSessionsClient(host.backend).get(link.id) as? ApiResult.Ok)?.value?.host?.sessionId?.takeIf { it.isNotBlank() }
                ?: return isError()
            if (host.expandedKey == key) host.collapse()
            open(chat)
            JsonObject(emptyMap())
        }
    }

    /**
     * `allternit://code/terminal/<id>`: handled in the app, no Allow and no browser. Only the built-in runtime card
     * may send it; any other app gets an error. Closes the sheet, attaches the Code terminal and switches to Code.
     */
    private fun openAllternitLink(uri: Uri): JsonElement {
        if (app.serverId != RUNTIMES_CONNECTOR) return isError()
        val segments = uri.pathSegments
        if (uri.host != "code" || segments.size != 2 || segments[0] != "terminal" || segments[1].isBlank()) return isError()
        val open = host.onOpenTerminal ?: return isError()
        if (host.expandedKey == key) host.collapse()
        open(segments[1])
        return JsonObject(emptyMap())
    }

    private fun requestDisplayMode(params: JsonObject): JsonElement {
        val mode = if (params.str("mode") == "fullscreen") "fullscreen" else "inline"
        if (mode == "fullscreen") host.expand(key) else if (host.expandedKey == key) host.collapse()
        return buildJsonObject { put("mode", mode) }
    }

    private fun isError(): JsonElement = buildJsonObject { put("isError", true) }

    // MARK: Host -> View

    private fun notifyView(method: String, params: JsonObject) {
        deliver(buildJsonObject {
            put("jsonrpc", "2.0")
            put("method", method)
            put("params", params)
        })
    }

    private fun deliver(msg: JsonObject) {
        if (destroyed) return
        val w = web ?: return
        w.evaluateJavascript("window.$JS_DELIVER&&window.$JS_DELIVER(${JsonPrimitive(msg.toString())})", null)
    }

    private companion object {
        const val LATEST_PROTOCOL_VERSION = "2026-01-26"
        val PROTOCOL_DATE = Regex("^\\d{4}-\\d{2}-\\d{2}$")
        /** The Live window tools of the runtimes connector (contract 4c). */
        val WINDOW_TOOLS = setOf("runtime_session_window", "runtime_session_window_input")
    }
}

// MARK: - Runtime cards (persisted `runtime_card` anchor parts)

/**
 * A persisted `runtime_card` anchor part (contract D-g) in a chat, bot or project transcript: the built-in
 * `allternit-runtimes` card. The newest anchor of a session draws the card; an earlier one draws a collapsed row.
 * No third-party chrome: the runtime's logo and name in the header, no line under it.
 */
@Composable
internal fun RuntimeCardPart(runtimeSessionId: String, anchorKey: String, latest: Boolean, backend: ChatBackend) {
    val c = AllternitTheme.colors
    val client = remember(backend) { RuntimeSessionsClient(backend) }
    val loaded by produceState<Pair<Boolean, RuntimeSession?>>(false to null, client, runtimeSessionId) {
        value = true to (client.get(runtimeSessionId) as? ApiResult.Ok)?.value
    }
    val session = loaded.second
    if (!loaded.first) {
        Text("Loading runtime…", color = c.textSecondary, fontSize = 13.sp)
        return
    }
    if (session == null) {
        Text("This runtime session is not available.", color = c.textSecondary, fontSize = 13.sp)
        return
    }
    if (!latest) {
        Row(
            Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(c.fillNeutral).padding(horizontal = 12.dp, vertical = 10.dp).testTag("runtimeCardCollapsed"),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            ProviderLogoMark(vendorBotLogoKey(session.runtimeId, session.gateway?.pack), 20.dp)
            Text("${session.name} · earlier in this chat", color = c.textSecondary, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        return
    }
    val app = remember(session.id, session.anchorSeq, session.name, session.runtimeId, session.avatar?.choice, session.gateway?.pack) {
        AnswerAppRegion(
            serverId = RUNTIMES_CONNECTOR,
            resourceUri = RUNTIME_CARD_URI,
            title = session.name,
            toolName = "open_runtime_session",
            toolInput = buildJsonObject {
                put("runtimeSessionId", session.id)
                put("anchorSeq", session.anchorSeq)
            },
            height = null,
            logoKey = vendorBotLogoKey(session.runtimeId, session.gateway?.pack),
            avatarChoice = session.avatar?.choice,
            runtimeId = session.runtimeId,
        )
    }
    AnswerCardTail(AnswerExtras(app = app), anchorKey, backend)
    // Bot-to-bot handoffs of a vendor bot's card (contract 4d), one row per link.
    if (session.isVendorBot) com.allternit.feature.chat.runtimes.RuntimeHandoffStrip(session.id, backend)
}
