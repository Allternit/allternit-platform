package com.allternit.feature.computer

import android.annotation.SuppressLint
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.Base64
import android.webkit.WebChromeClient
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.IntSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR
import com.allternit.feature.chat.RuntimeCall
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import kotlin.coroutines.cancellation.CancellationException
import kotlin.math.max
import kotlin.math.min

/** Action kind → highlight colour (iOS ACIActionPalette). */
private fun actionColor(kind: String?): Color = when (kind?.lowercase()) {
    "type" -> Color(0xFFA855F7)
    "scroll" -> Color(0xFFFBBF24)
    "read" -> Color(0xFF3B82F6)
    "navigate" -> Color(0xFF22C55E)
    "extract" -> Color(0xFFF97316)
    else -> Color(0xFF63FCF1)
}

private val Red = Color(0xFFEF4444)

data class AciTraceLine(val id: Int, val text: String, val kind: String?)

/** A live ACI run (iOS ACIAgentRunViewModel): start, stream, stop, approve / deny, retry. */
class AciRunModel(
    private val goal: String,
    private val client: AciAgentClient,
    /** A run that already exists (a push or link): follow it on this computer instead of starting one. */
    attachComputerId: String? = null,
    attachRunId: String? = null,
) {
    var status by mutableStateOf(AciRunStatus.Idle)
        private set
    var adapterId by mutableStateOf<String?>(null)
        private set
    var stepIndex by mutableStateOf<Int?>(null)
        private set
    var totalSteps by mutableStateOf<Int?>(null)
        private set
    var currentAction by mutableStateOf<AciAction?>(null)
        private set
    var screenshot by mutableStateOf<ImageBitmap?>(null)
        private set
    var errorMessage by mutableStateOf<String?>(null)
        private set
    val traceLines = mutableStateListOf<AciTraceLine>()

    /** A one-shot sentence for the person (iOS `lastMessage`): the server's note on an approve, or "Approve from your signed-in app." */
    var lastMessage by mutableStateOf<String?>(null)

    /** What the run is waiting on: a credential or action approval, a "needs you", or a block. Null when nothing. */
    var gate by mutableStateOf<AciRunGate?>(null)
        private set
    /** Who is acting (from `computer.action`), for the cursor badge and the "<bot> is working" line. */
    var actor by mutableStateOf<AciActor?>(null)
        private set
    /** The agent cursor as fractions of the screen (x / screen_w, y / screen_h), or null before the first action. */
    var cursor by mutableStateOf<Pair<Float, Float>?>(null)
        private set
    var guide by mutableStateOf<String?>(null)
        private set
    private var guideExpiry: Job? = null

    var actionStep by mutableStateOf<Int?>(null)
        private set
    val botName: String get() = actor?.name?.takeIf { it.isNotBlank() } ?: "Your bot"

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var runId: String? = null
    private var job: Job? = null
    private var eventsJob: Job? = null
    private var computerId: String? = attachComputerId
    /** The computer to address when it is not the picked one (an attached run or a re-run). */
    private var target: String? = attachComputerId
    private val attached: Boolean get() = attachedRun != null
    private var attachedRun: String? = attachRunId
    private var counter = 0

    /** True while this person holds control of the computer ("You have control"). */
    var controlHeld by mutableStateOf(false)
        private set
    var controlBusy by mutableStateOf(false)
        private set
    var controlError by mutableStateOf<String?>(null)
        private set
    private var displayRunId: String? = null
    private var frameJob: Job? = null
    /** Pixels of the bot's screen, from `computer.action`, for mapping taps. */
    private var screenW: Double? = null
    private var screenH: Double? = null
    private var started = false

    val requiresApproval: Boolean get() = status == AciRunStatus.WaitingApproval
    val isActive: Boolean get() = status in setOf(AciRunStatus.Idle, AciRunStatus.Running, AciRunStatus.WaitingApproval, AciRunStatus.Unknown)

    fun start() {
        if (started) return
        started = true
        job = scope.launch {
            try {
                val id = attachedRun
                if (id != null) {
                    // A followed run may not be on the ACI stream (a browser run from the extension): its computer events still drive the view.
                    runId = id
                    status = AciRunStatus.Running
                    listenToComputer(id)
                    runCatching { client.stream(id).collect { apply(it) } }.onFailure { if (it is CancellationException) throw it }
                    eventsJob?.join()
                    return@launch
                }
                val run = client.startRun(goal)
                runId = run.sessionId
                if (adapterId == null) adapterId = run.adapterId
                listenToComputer(run.sessionId)
                client.stream(run.sessionId).collect { apply(it) }
                if (isActive) status = AciRunStatus.Done
            } catch (e: CancellationException) {
                throw e
            } catch (e: Throwable) {
                errorMessage = e.message ?: "The run stopped."
                status = AciRunStatus.Error
            }
        }
    }

    /** The computer's toolset events for this run: cursor, credential approvals, needs-you and blocks. A failed stream just means no gates. */
    private fun listenToComputer(run: String) {
        val id = computerId ?: client.currentComputerId() ?: return
        computerId = id
        eventsJob?.cancel()
        eventsJob = scope.launch {
            try {
                client.toolsetEvents(id, target).collect { e -> if (e.runId == null || e.runId == run) applyComputer(e) }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Throwable) {
            }
        }
        // A screen opened late (from a notification) missed the event: ask what is open.
        refreshHumanAsk()
    }

    /** Back in the foreground: reconnect a dropped event stream, and ask again what is open. */
    fun onForeground() {
        val run = runId ?: return
        if (eventsJob?.isActive == false) listenToComputer(run) else refreshHumanAsk()
    }

    private fun refreshHumanAsk() {
        val id = computerId ?: return
        val t = target
        scope.launch {
            val found = withContext(Dispatchers.IO) { runCatching { client.humanAsk(id, t) }.getOrNull() } ?: return@launch
            if (id != computerId) return@launch
            val ask = found.ask?.takeIf { it.runId == null || it.runId == runId }
            val current = gate
            val oneApp = current is AciRunGate.NeedsYou && current.askId != null
            if (ask != null) {
                if (current == null || oneApp) gate = ask
            } else if (oneApp) gate = null
        }
    }

    /** A one-app ask whose sheet the person swiped away; the bottom bar brings it back. */
    var hiddenAskId by mutableStateOf<String?>(null)
        private set
    /** A "Click when done" is on its way. */
    var humanBusy by mutableStateOf(false)
        private set
    var humanError by mutableStateOf<String?>(null)
        private set
    /** Inputs go out one at a time, in the order they were made. */
    private val inputOrder = Mutex()

    fun showAsk() { hiddenAskId = null }

    internal suspend fun humanPicture(askId: String, after: String?): AciHumanPicture {
        val id = computerId ?: return AciHumanPicture.Lost
        val t = target
        return try {
            withContext(Dispatchers.IO) { client.humanPicture(id, askId, after, t) }
        } catch (e: CancellationException) {
            throw e
        } catch (_: Throwable) {
            AciHumanPicture.Lost
        }
    }

    /** The server says this ask is over. */
    fun humanClosed(askId: String) {
        if ((gate as? AciRunGate.NeedsYou)?.askId != askId) return
        gate = null
        refreshHumanAsk()
    }

    fun humanTap(askId: String, x: Float, y: Float) = sendHumanInput(askId, "tap", x = x, y = y)
    fun humanType(askId: String, text: String) = sendHumanInput(askId, "type", text = text)
    fun humanKey(askId: String, key: String) = sendHumanInput(askId, "key", key = key)

    private fun sendHumanInput(askId: String, kind: String, x: Float? = null, y: Float? = null, text: String? = null, key: String? = null) {
        scope.launch { deliverHumanInput(askId, kind, x, y, text, key) }
    }

    private class HumanScroll(val askId: String, val x: Float, val y: Float, val dy: Float)
    private var pendingScroll: HumanScroll? = null
    private var scrollJob: Job? = null

    /** A drag sends many moves: they add up while one request is in flight, so there is never more than one. */
    fun humanScroll(askId: String, x: Float, y: Float, dy: Float) {
        if (dy == 0f) return
        val waiting = pendingScroll?.takeIf { it.askId == askId }
        pendingScroll = HumanScroll(askId, x, y, ((waiting?.dy ?: 0f) + dy).coerceIn(-5f, 5f))
        if (scrollJob?.isActive == true) return
        scrollJob = scope.launch {
            while (true) {
                val next = pendingScroll ?: break
                pendingScroll = null
                deliverHumanInput(next.askId, "scroll", x = next.x, y = next.y, dy = next.dy)
            }
        }
    }

    private suspend fun deliverHumanInput(
        askId: String, kind: String, x: Float? = null, y: Float? = null, text: String? = null, key: String? = null, dy: Float? = null,
    ) {
        val id = computerId ?: return
        val t = target
        val r = inputOrder.withLock {
            withContext(Dispatchers.IO) { runCatching { client.humanInput(id, askId, kind, t, x, y, text, key, dy) }.getOrNull() }
        }
        if (r is RuntimeCall.Ok) humanError = null
        else if (r is RuntimeCall.Http && (r.code == "no_open_ask" || r.code == "ask_changed")) humanClosed(askId)
        else humanError = "That didn't reach your computer. Try again."
    }

    private fun finishAsk(askId: String) {
        val id = computerId ?: return
        if (humanBusy) return
        humanBusy = true
        humanError = null
        val t = target
        scope.launch {
            val r = withContext(Dispatchers.IO) { runCatching { client.humanWindow(id, askId, "done", t) }.getOrNull() }
            when {
                // The next ask may already be up: close only this one.
                r is RuntimeCall.Ok -> if ((gate as? AciRunGate.NeedsYou)?.askId == askId) gate = null
                r is RuntimeCall.Http && (r.code == "no_open_ask" || r.code == "ask_changed") -> humanClosed(askId)
                r is RuntimeCall.Http && (r.status == 401 || r.status == 403) -> humanError = "Sign in to Allternit again, then try again."
                else -> humanError = "Couldn't reach your computer. Try again."
            }
            humanBusy = false
        }
    }

    private fun applyComputer(e: AciComputerEvent) {
        when (e) {
            is AciComputerEvent.Action -> {
                e.actor?.let { actor = it }
                e.step?.let { actionStep = it }
                val x = e.x
                val y = e.y
                val w = e.screenW
                val h = e.screenH
                if (w != null && h != null && w > 0 && h > 0) { screenW = w; screenH = h }
                if (x != null && y != null && w != null && h != null && w > 0 && h > 0) {
                    guideExpiry?.cancel()
                    guide = e.guide?.takeIf { x >= 0 && y >= 0 && x < w && y < h }
                    if (guide != null) {
                        guideExpiry = scope.launch {
                            kotlinx.coroutines.delay(8000)
                            guide = null
                            cursor = null
                        }
                    }
                    cursor = (x / w).toFloat().coerceIn(0f, 1f) to (y / h).toFloat().coerceIn(0f, 1f)
                }
            }
            is AciComputerEvent.ConfirmationRequired -> gate = AciRunGate.Approval(e)
            is AciComputerEvent.HumanRequested -> {
                humanError = null
                gate = AciRunGate.NeedsYou(e.runId, e.reason, e.secret, e.kind, e.steps, e.askId, e.app, e.picture)
            }
            is AciComputerEvent.HumanResumed -> {
                val g = gate as? AciRunGate.NeedsYou
                if (g != null && (e.askId == null || g.askId == null || g.askId == e.askId)) gate = null
            }
            is AciComputerEvent.HumanWindowChanged -> {
                val g = gate as? AciRunGate.NeedsYou
                if (g == null) refreshHumanAsk() else if (g.askId == e.askId) gate = g.copy(app = e.app ?: g.app)
            }
            is AciComputerEvent.BlockDetected -> gate = AciRunGate.Blocked(e)
            is AciComputerEvent.BlockResolved -> if (gate is AciRunGate.Blocked) gate = null
            is AciComputerEvent.AgentDisplay -> {
                displayRunId = e.runId ?: runId
                startFrames()
            }
        }
    }

    /** The typed secret goes to the masked box. The value is passed straight to the request; never stored or logged here. */
    fun submitSecret(text: String, saveAs: String?) {
        if (gate !is AciRunGate.NeedsYou || text.isEmpty()) return
        gate = null
        val id = computerId ?: return
        val t = target
        io { client.submitSecret(id, text, saveAs, t) }
    }

    fun dismissGate() {
        val askId = (gate as? AciRunGate.NeedsYou)?.askId
        if (askId != null) hiddenAskId = askId else gate = null
    }

    /** Approve (once, or `scope = "run"`). The sheet has already confirmed with the device lock. */
    fun approveGate(scope: String?) {
        val g = gate as? AciRunGate.Approval ?: return
        gate = null
        val t = target
        this.scope.launch {
            // "For this task" was asked but the server approved once, or only the signed-in app may approve: say so.
            val r = withContext(Dispatchers.IO) { runCatching { client.approveHandoffResult(g.request.approvalId, scope, t) }.getOrNull() }
            r?.message?.let { lastMessage = it }
        }
    }

    fun denyGate() {
        val g = gate as? AciRunGate.Approval ?: return
        gate = null
        io { client.denyHandoff(g.request.approvalId, target) }
    }

    /** Continue after "needs you" (human-done) or after a block (block-resolve continue). */
    fun continueGate() {
        val g = gate ?: return
        if (g is AciRunGate.NeedsYou && g.askId != null) { finishAsk(g.askId); return }
        gate = null
        val id = computerId ?: return
        io { if (g is AciRunGate.Blocked) client.blockResolve(id, "continue", target = target) else client.humanDone(id, target) }
    }

    fun stopGate() {
        val g = gate
        gate = null
        val id = computerId
        val t = target
        if (g is AciRunGate.Blocked && id != null) io { client.blockResolve(id, "stop", target = t) }
        if (g is AciRunGate.NeedsYou && g.secret && id != null) io { client.cancelSecret(id, t) }
        val askId = (g as? AciRunGate.NeedsYou)?.askId
        if (askId != null && id != null) io { client.humanWindow(id, askId, "stop", t) }
        stop()
    }

    /** Re-run on another computer: resolve the block as `rerun`, start a fresh run there with `rerun_of`, and open it. */
    fun rerun(target: AciRerunTarget) {
        if (gate !is AciRunGate.Blocked) return
        gate = null
        val original = runId
        val id = computerId
        val t = this.target
        scope.launch {
            if (id != null) withContext(Dispatchers.IO) { runCatching { client.blockResolve(id, "rerun", target.computerId, t) } }
            runCatching { withContext(Dispatchers.IO) { client.startComputerRun(target.computerId, goal, original, target.runtimeId) } }
                .onSuccess { run ->
                    lastMessage = "Re-running on ${target.name}"
                    if (run != null) open(run, target.runtimeId ?: target.computerId)
                }
                .onFailure {
                    lastMessage = if (it is AciAgentClient.ComputerUnavailable) "Your Mac isn't reachable" else "Couldn't start the re-run on ${target.name}"
                }
        }
    }

    /** Points this screen at another run (the re-run) and follows it. */
    private fun open(newRun: String, computer: String) {
        job?.cancel(); eventsJob?.cancel(); frameJob?.cancel()
        if (controlHeld) { val old = computerId; val t = target; if (old != null) io { client.releaseControl(old, t) } }
        controlHeld = false
        displayRunId = null
        computerId = computer
        target = computer
        attachedRun = newRun
        runId = newRun
        gate = null
        guideExpiry?.cancel()
        guide = null
        cursor = null
        screenshot = null
        traceLines.clear()
        errorMessage = null
        status = AciRunStatus.Running
        started = false
        start()
    }

    /** Take over: the bot's calls are refused while this person holds control. */
    fun takeOver() {
        val id = computerId ?: client.currentComputerId() ?: return
        if (controlHeld || controlBusy) return
        computerId = id
        controlBusy = true
        controlError = null
        val t = target
        scope.launch {
            val ok = withContext(Dispatchers.IO) { runCatching { client.takeControl(id, t) }.getOrDefault(false) }
            controlBusy = false
            if (ok) { controlHeld = true; startFrames() } else controlError = "Couldn't take control."
        }
    }

    fun handBack() {
        if (!controlHeld) return
        controlHeld = false
        val id = computerId ?: return
        val t = target
        io { client.releaseControl(id, t) }
    }

    /** A tap on the live view, as fractions (0..1) of the screen. */
    fun tap(fx: Float, fy: Float) = sendMouse("click", fx, fy)

    /** A swipe: dragging up scrolls the page down, like a finger. */
    fun scroll(fx: Float, fy: Float, up: Boolean) = sendMouse("scroll", fx, fy, if (up) "down" else "up", 3)

    fun type(text: String) {
        val id = computerId ?: return
        if (!controlHeld || text.isEmpty()) return
        val t = target
        io { client.keyboard(id, text = text, target = t) }
    }

    fun press(key: String) {
        val id = computerId ?: return
        if (!controlHeld) return
        val t = target
        io { client.keyboard(id, key = key, target = t) }
    }

    private fun sendMouse(action: String, fx: Float, fy: Float, button: String? = null, amount: Int? = null) {
        val id = computerId ?: return
        if (!controlHeld) return
        // The API takes screen pixels: the bot's screen size, else the frame's.
        val w = screenW ?: screenshot?.width?.toDouble() ?: return
        val h = screenH ?: screenshot?.height?.toDouble() ?: return
        val x = (fx.coerceIn(0f, 1f) * w).toInt()
        val y = (fy.coerceIn(0f, 1f) * h).toInt()
        val t = target
        io { client.mouse(id, action, x, y, button, amount, t) }
    }

    /** Polls the computer's screen (or the run's own display on Linux) while the live view needs frames the run stream does not carry. */
    private fun startFrames() {
        frameJob?.cancel()
        frameJob = scope.launch {
            while (true) {
                val id = computerId ?: client.currentComputerId()
                if (id != null) {
                    val bytes = withContext(Dispatchers.IO) { runCatching { client.screenshot(id, displayRunId, target) }.getOrNull() }
                    val bmp = bytes?.let { withContext(Dispatchers.Default) { runCatching { BitmapFactory.decodeByteArray(it, 0, it.size) }.getOrNull() } }
                    if (bmp != null) screenshot = bmp.asImageBitmap()
                }
                kotlinx.coroutines.delay(if (controlHeld) 700 else 1500)
            }
        }
    }

    private fun io(block: suspend () -> Unit) {
        CoroutineScope(Dispatchers.IO).launch { runCatching { block() } }
    }

    fun stop() {
        job?.cancel()
        job = null
        eventsJob?.cancel()
        frameJob?.cancel()
        handBack()
        if (!isActive) return
        status = AciRunStatus.Done
        lastMessage = "Stopped"
        val id = runId ?: return
        val t = target
        CoroutineScope(Dispatchers.IO).launch { runCatching { client.stop(id, t) } }
    }

    /** Leaving the screen stops a live run (iOS leave()). */
    fun leave() {
        // A run followed from a push belongs to someone else's session: leaving only stops watching.
        if (attached || !isActive) { job?.cancel(); handBack() } else stop()
        eventsJob?.cancel()
        frameJob?.cancel()
        scope.cancel()
    }

    fun approve(deny: Boolean) {
        val id = runId ?: return
        if (!requiresApproval) return
        status = AciRunStatus.Running
        currentAction = null
        CoroutineScope(Dispatchers.IO).launch { runCatching { client.approve(id, deny) } }
    }

    fun retry() {
        job?.cancel()
        eventsJob?.cancel()
        frameJob?.cancel()
        gate = null
        guideExpiry?.cancel()
        guide = null
        cursor = null
        runId = attachedRun
        errorMessage = null
        status = AciRunStatus.Idle
        started = false
        start()
    }

    private suspend fun apply(e: AciEvent) {
        when (e) {
            is AciEvent.State -> {
                if (e.status != null) status = AciRunStatus.of(e.status)
                e.lastMessage?.let { lastMessage = it }
                e.adapterId?.let { adapterId = it }
                e.stepIndex?.let { stepIndex = it }
                e.totalSteps?.let { totalSteps = it }
                if (e.hasCurrentAction) {
                    currentAction = e.currentAction
                    e.currentAction?.let { a -> trace(a.label ?: a.selector ?: a.type ?: "Action", a.type) }
                }
            }
            is AciEvent.Screenshot -> {
                val bmp: Bitmap? = withContext(Dispatchers.Default) {
                    runCatching { Base64.decode(e.base64, Base64.DEFAULT).let { BitmapFactory.decodeByteArray(it, 0, it.size) } }.getOrNull()
                }
                if (bmp != null) screenshot = bmp.asImageBitmap()
            }
            is AciEvent.Trace -> {
                e.message?.let { lastMessage = it; trace(it, null) }
                e.adapterId?.let { adapterId = it }
            }
            AciEvent.Done -> if (isActive) status = AciRunStatus.Done
        }
    }

    private fun trace(text: String, kind: String?) {
        if (text.isEmpty() || traceLines.lastOrNull()?.text == text) return
        counter += 1
        traceLines.add(AciTraceLine(counter, text, kind))
        if (traceLines.size > 100) traceLines.removeRange(0, traceLines.size - 100)
    }
}

/**
 * A live agent run (iOS ACIAgentRunView): the COMPUTER USE strip (status dot, message, step, adapter),
 * the screenshot with the action highlight and scanlines, the trace log, and Approve / Deny / Stop.
 */
@Composable
internal fun AciAgentRunView(
    goal: String,
    client: AciAgentClient,
    onExit: () -> Unit,
    /** A run that already exists (an `aci.attention` push): its computer and run id. Follow it, do not start one. */
    computerId: String? = null,
    runId: String? = null,
    controls: @Composable () -> Unit = {},
) {
    val c = AllternitTheme.colors
    val model = remember(goal, computerId, runId) { AciRunModel(goal, client, computerId, runId) }
    DisposableEffect(model) {
        model.start()
        onDispose { model.leave() }
    }
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    DisposableEffect(model, lifecycle) {
        val observer = LifecycleEventObserver { _, e -> if (e == Lifecycle.Event.ON_START) model.onForeground() }
        lifecycle.addObserver(observer)
        onDispose { lifecycle.removeObserver(observer) }
    }
    BackHandler { onExit() }
    val dot = when (model.status) {
        AciRunStatus.Running -> AllternitStatic.StatusSuccess
        AciRunStatus.WaitingApproval -> AllternitStatic.StatusWarning
        AciRunStatus.Done -> AllternitStatic.StatusInfo
        AciRunStatus.Blocked, AciRunStatus.Error -> Red
        else -> c.textSecondary
    }
    val pulsing = model.status == AciRunStatus.Running || model.status == AciRunStatus.WaitingApproval
    val pulse by rememberInfiniteTransition(label = "aciPulse").animateFloat(1f, 0.45f, infiniteRepeatable(tween(900), RepeatMode.Reverse), label = "aciDot")
    val message = model.lastMessage?.takeIf { it.isNotEmpty() } ?: goal.ifEmpty { if (model.status == AciRunStatus.Done) "Task complete" else "Waiting…" }
    val adapter = model.adapterId?.let { id -> id.split(".").drop(1).joinToString(".").ifEmpty { id } }
    val warm = c.borderStrong

    Column(Modifier.fillMaxSize().background(c.bgPrimary).testTag("aciAgentRun")) {
        Row(Modifier.fillMaxWidth().height(34.dp).background(c.bgSecondary).padding(horizontal = 12.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Text("‹ Close", color = c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold,
                modifier = Modifier.clip(RoundedCornerShape(8.dp)).border(1.dp, c.borderSubtle, RoundedCornerShape(8.dp)).clickable { onExit() }
                    .padding(horizontal = 8.dp, vertical = 4.dp).testTag("aciRunClose"))
            Box(Modifier.size(7.dp).clip(CircleShape).background(dot.copy(alpha = if (pulsing) pulse else 1f)))
            Text("COMPUTER USE", color = warm, fontSize = 10.sp, fontWeight = FontWeight.Bold, fontFamily = FontFamily.Monospace, letterSpacing = 1.2.sp)
            Divider()
            Text(message, color = if (model.requiresApproval) Color(0xFFFDE68A) else c.textSecondary, fontSize = 11.sp,
                fontWeight = if (model.requiresApproval) FontWeight.SemiBold else FontWeight.Normal, maxLines = 1, modifier = Modifier.weight(1f))
            val step = model.stepIndex
            val total = model.totalSteps
            if (step != null && total != null && total > 1) {
                Divider()
                Text("$step/$total", color = warm, fontSize = 10.sp, fontWeight = FontWeight.Bold, fontFamily = FontFamily.Monospace)
            }
            if (adapter != null) {
                Divider()
                Text(adapter, color = c.textSecondary.copy(alpha = 0.6f), fontSize = 10.sp, fontFamily = FontFamily.Monospace, maxLines = 1)
            }
        }
        BoxWithConstraints(Modifier.weight(1f).fillMaxWidth(), contentAlignment = Alignment.Center) {
            val shot = model.screenshot
            val err = model.errorMessage
            // While one app is being asked for, the whole desktop stays off this screen.
            val ask = (model.gate as? AciRunGate.NeedsYou)?.takeIf { it.askId != null && it.picture }
            when {
                ask != null && err == null -> Text("Only ${ask.app ?: "that app"} is shown while you're needed.", color = c.textSecondary,
                    fontSize = 13.sp, textAlign = TextAlign.Center, modifier = Modifier.padding(24.dp))
                err != null -> Column(Modifier.padding(24.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(10.dp)) {
                    Icon(painterResource(DesignR.drawable.ph_warning), null, tint = c.textSecondary, modifier = Modifier.size(24.dp))
                    Text(err, color = Red, fontSize = 11.sp, fontFamily = FontFamily.Monospace, textAlign = TextAlign.Center)
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        OutlineButton("Retry", c.accentBrowser, "aciRunRetry") { model.retry() }
                        OutlineButton("Close", c.textSecondary, "aciRunCloseError") { onExit() }
                    }
                }
                shot != null -> {
                    val density = LocalDensity.current
                    val wPx = with(density) { maxWidth.toPx() }
                    val hPx = with(density) { maxHeight.toPx() }
                    val scale = min(wPx / max(shot.width, 1), hPx / max(shot.height, 1))
                    val dw = shot.width * scale
                    val dh = shot.height * scale
                    val ox = (wPx - dw) / 2
                    val oy = (hPx - dh) / 2
                    val action = model.currentAction
                    val color = actionColor(action?.type)
                    Canvas(Modifier.fillMaxSize()) {
                        drawImage(shot, IntOffset.Zero, IntSize(shot.width, shot.height), IntOffset(ox.toInt(), oy.toInt()), IntSize(dw.toInt(), dh.toInt()))
                        val ax = action?.x
                        val ay = action?.y
                        if (ax != null && ay != null) {
                            val left = ox + ax.toFloat() * scale
                            val top = oy + ay.toFloat() * scale
                            val bw = max((action?.width ?: 40.0).toFloat() * scale, 1f)
                            val bh = max((action?.height ?: 20.0).toFloat() * scale, 1f)
                            drawRoundRect(color.copy(alpha = 0.07f), androidx.compose.ui.geometry.Offset(left, top), androidx.compose.ui.geometry.Size(bw, bh), androidx.compose.ui.geometry.CornerRadius(4.dp.toPx()))
                            drawRoundRect(color.copy(alpha = 0.85f), androidx.compose.ui.geometry.Offset(left, top), androidx.compose.ui.geometry.Size(bw, bh), androidx.compose.ui.geometry.CornerRadius(4.dp.toPx()),
                                style = androidx.compose.ui.graphics.drawscope.Stroke(2.dp.toPx()))
                        }
                        var y = 3.dp.toPx()
                        while (y < size.height) {
                            drawRect(Color.Black.copy(alpha = 0.06f), androidx.compose.ui.geometry.Offset(0f, y), androidx.compose.ui.geometry.Size(size.width, 1f))
                            y += 4.dp.toPx()
                        }
                    }
                    if (model.controlHeld) {
                        // While you hold control: a tap clicks there, a swipe scrolls. Positions go to the API as screen fractions.
                        Box(Modifier.fillMaxSize().border(2.dp, c.textPrimary.copy(alpha = 0.5f))
                            .pointerInput(shot, ox, oy, dw, dh) {
                                detectTapGestures { p -> model.tap((p.x - ox) / dw, (p.y - oy) / dh) }
                            }
                            .pointerInput(shot, ox, oy, dw, dh) {
                                var dy = 0f
                                var start = androidx.compose.ui.geometry.Offset.Zero
                                detectDragGestures(
                                    onDragStart = { start = it; dy = 0f },
                                    onDrag = { _, d -> dy += d.y },
                                    onDragEnd = { if (kotlin.math.abs(dy) > 14f) model.scroll((start.x - ox) / dw, (start.y - oy) / dh, up = dy < 0) },
                                )
                            }.testTag("aciTakeOverLayer"))
                    }
                    model.cursor?.let { (fx, fy) ->
                        // The agent cursor and the bot's badge, from computer.action x/y over screen_w/screen_h.
                        val cx = with(density) { (ox + fx * dw).toDp() }
                        val cy = with(density) { (oy + fy * dh).toDp() }
                        val botColor = runCatching { Color(android.graphics.Color.parseColor(model.actor?.color ?: "")) }.getOrDefault(c.accentBrowser)
                        Box(Modifier.align(Alignment.TopStart).offset(cx - 6.dp, cy - 6.dp).size(12.dp).clip(CircleShape).background(botColor)
                            .border(2.dp, Color.White, CircleShape).testTag("aciAgentCursor"))
                        val guide = model.guide
                        if (guide != null) {
                            Box(Modifier.align(Alignment.TopStart).offset(cx - 17.dp, cy - 17.dp).size(34.dp)
                                .border(3.dp, botColor, CircleShape).padding(1.dp).border(1.dp, Color.White, CircleShape))
                        }
                        val labelWidth = with(density) { (dw * 0.44f).toDp() }
                        val labelX = if (guide != null && fx > 0.5f) cx - labelWidth - 8.dp else cx + 8.dp
                        val labelY = if (guide != null && fy > 0.5f) cy - 34.dp else cy + 4.dp
                        Text(guide ?: model.botName, maxLines = 1, color = Color.White, fontSize = 10.sp, fontWeight = FontWeight.SemiBold,
                            modifier = Modifier.align(Alignment.TopStart).offset(labelX, labelY)
                                .then(if (guide != null) Modifier.width(labelWidth) else Modifier).clip(RoundedCornerShape(6.dp)).background(botColor)
                                .padding(horizontal = 6.dp, vertical = 2.dp).testTag("aciAgentBadge"))
                    }
                    val label = action?.label ?: action?.selector
                    val ax = action?.x
                    val ay = action?.y
                    if (!label.isNullOrEmpty() && ax != null && ay != null) {
                        val lx = with(density) { (ox + ax.toFloat() * scale).toDp() }
                        val ly = with(density) { max(oy + ay.toFloat() * scale - 20.dp.toPx(), 0f).toDp() }
                        Text((action?.type?.let { "${it.uppercase()} · " } ?: "") + label, color = color, fontSize = 9.sp, fontWeight = FontWeight.Bold,
                            fontFamily = FontFamily.Monospace, letterSpacing = 0.6.sp,
                            modifier = Modifier.align(Alignment.TopStart).offset(lx, ly).clip(RoundedCornerShape(4.dp)).background(c.bgSecondary)
                                .border(1.dp, color.copy(alpha = 0.4f), RoundedCornerShape(4.dp)).padding(horizontal = 6.dp, vertical = 2.dp))
                    }
                }
                model.traceLines.isEmpty() && model.status == AciRunStatus.Idle -> Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(16.dp)) {
                    CircularProgressIndicator(Modifier.size(28.dp), color = c.textSecondary, strokeWidth = 2.dp)
                    Text("CONNECTING", color = c.textSecondary.copy(alpha = 0.6f), fontSize = 10.sp, fontFamily = FontFamily.Monospace, letterSpacing = 3.sp)
                    OutlineButton("Close", c.textSecondary, "aciRunCloseConnecting") { onExit() }
                }
                else -> Column(Modifier.padding(horizontal = 24.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(
                        when (model.status) {
                            AciRunStatus.Done -> "TASK COMPLETE"
                            AciRunStatus.Blocked -> "RUN BLOCKED"
                            AciRunStatus.Error -> "RUN ERROR"
                            else -> "NO LIVE VIDEO"
                        },
                        color = c.textSecondary.copy(alpha = 0.6f), fontSize = 10.sp, fontFamily = FontFamily.Monospace, letterSpacing = 3.sp,
                    )
                    Text("This backend streams status and actions only — no screen video.", color = c.textSecondary.copy(alpha = 0.45f), fontSize = 10.sp,
                        fontFamily = FontFamily.Monospace, textAlign = TextAlign.Center)
                }
            }
        }
        val listState = rememberLazyListState()
        LaunchedEffect(model.traceLines.size) { if (model.traceLines.isNotEmpty()) listState.animateScrollToItem(model.traceLines.lastIndex) }
        LazyColumn(Modifier.fillMaxWidth().height(84.dp).background(c.bgSecondary).padding(horizontal = 12.dp, vertical = 6.dp), state = listState) {
            items(model.traceLines, key = { it.id }) { line ->
                Text(line.text, color = if (line.kind != null) actionColor(line.kind) else c.textSecondary, fontSize = 10.sp, fontFamily = FontFamily.Monospace, maxLines = 1)
            }
        }
        controls()
        if (model.status == AciRunStatus.Running && (model.actor != null || runId != null)) {
            val n = model.actionStep ?: model.stepIndex
            Column(Modifier.fillMaxWidth().background(c.bgSecondary).padding(horizontal = 16.dp, vertical = 6.dp).testTag("aciWorkingLine"),
                verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text(model.botName + " is working" + (n?.let { " · step $it" } ?: ""), color = c.textSecondary, fontSize = 12.sp, maxLines = 1, modifier = Modifier.weight(1f))
                    if (model.controlHeld) OutlineButton("Hand back", c.textPrimary, "aciRunHandBack") { model.handBack() }
                    else OutlineButton("Take over", c.textPrimary, "aciRunTakeOver") { if (!model.controlBusy) model.takeOver() }
                    OutlineButton("Stop", Red, "aciRunStopWorking") { model.stop() }
                }
                if (model.controlHeld) {
                    Text("You have control · Hand back", color = c.textPrimary, fontSize = 10.sp, fontWeight = FontWeight.SemiBold)
                    TakeOverKeys(onType = { model.type(it) }, onKey = { model.press(it) })
                } else model.controlError?.let { Text(it, color = Red, fontSize = 10.sp) }
            }
        }
        Row(Modifier.fillMaxWidth().background(c.bgSecondary).padding(horizontal = 16.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            if (model.requiresApproval) {
                OutlineButton("Deny", c.textSecondary, "aciRunDeny") { model.approve(deny = true) }
                Text("Approve", color = c.bgPrimary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.clip(RoundedCornerShape(8.dp)).background(AllternitStatic.StatusWarning).clickable { model.approve(deny = false) }
                        .padding(horizontal = 14.dp, vertical = 7.dp).testTag("aciRunApprove"))
            }
            val hidden = (model.gate as? AciRunGate.NeedsYou)?.takeIf { it.askId != null && it.askId == model.hiddenAskId }
            if (hidden != null) {
                Box(Modifier.heightIn(min = 48.dp), contentAlignment = Alignment.Center) {
                    OutlineButton("${hidden.app ?: model.botName} needs you", c.textPrimary, "aciRunShowAsk") { model.showAsk() }
                }
            }
            Spacer(Modifier.weight(1f))
            if (model.isActive && !(model.status == AciRunStatus.Running && (model.actor != null || runId != null))) OutlineButton("■ Stop", Red, "aciRunStop") { model.stop() }
        }
    }
    RunGateHost(model)
}

/** Text box and Return for the person who took over: typed text goes to the computer's keyboard route. */
@Composable
private fun TakeOverKeys(onType: (String) -> Unit, onKey: (String) -> Unit) {
    val c = AllternitTheme.colors
    var text by remember { mutableStateOf("") }
    fun send() { if (text.isNotEmpty()) { onType(text); text = "" } }
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Box(Modifier.weight(1f).clip(RoundedCornerShape(10.dp)).background(c.fillNeutral).padding(8.dp)) {
            if (text.isEmpty()) Text("Type to the computer", color = c.textTertiary, fontSize = 13.sp)
            BasicTextField(text, { text = it }, singleLine = true, textStyle = TextStyle(color = c.textPrimary, fontSize = 13.sp), cursorBrush = SolidColor(c.textPrimary),
                keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Send), keyboardActions = KeyboardActions(onSend = { send() }),
                modifier = Modifier.fillMaxWidth().testTag("aciTakeOverText"))
        }
        OutlineButton("Send", c.textPrimary, "aciTakeOverSend") { send() }
        OutlineButton("Return", c.textPrimary, "aciTakeOverReturn") { onKey("Return") }
    }
}

@Composable
private fun RunGateHost(model: AciRunModel) {
    // Before the early return: the gate is already cleared when an approve answers.
    val context = androidx.compose.ui.platform.LocalContext.current
    model.lastMessage?.let { m -> LaunchedEffect(m) { android.widget.Toast.makeText(context, m, android.widget.Toast.LENGTH_LONG).show(); model.lastMessage = null } }
    val g = model.gate ?: return
    if (g is AciRunGate.NeedsYou && g.askId != null && g.askId == model.hiddenAskId) return
    AciRunGateSheet(
        gate = g, botName = model.botName,
        onApprove = { model.approveGate(it) }, onDeny = { model.denyGate() },
        onContinue = { model.continueGate() }, onStop = { model.stopGate() },
        onRerun = { model.rerun(it) }, onSecret = { text, saveAs -> model.submitSecret(text, saveAs) },
        onDismiss = { model.dismissGate() },
        humanBusy = model.humanBusy, humanError = model.humanError,
        humanAsk = { AciHumanAskContent(model, it) },
    )
}

@Composable
private fun Divider() = Box(Modifier.width(1.dp).height(12.dp).background(AllternitTheme.colors.borderSubtle))

@Composable
private fun OutlineButton(title: String, color: Color, tag: String, onClick: () -> Unit) {
    Text(title, color = color, fontSize = 12.sp, fontWeight = FontWeight.SemiBold,
        modifier = Modifier.clip(RoundedCornerShape(8.dp)).border(1.dp, color.copy(alpha = 0.4f), RoundedCornerShape(8.dp)).clickable { onClick() }
            .padding(horizontal = 14.dp, vertical = 7.dp).testTag(tag))
}

/**
 * The in-app browser (iOS ACIWebBrowserView): back, the search / URL field with a spinner, the
 * progress line, the page, and back / forward with Extension Chat, whose sheet starts an agent run.
 */
@OptIn(ExperimentalMaterial3Api::class)
@SuppressLint("SetJavaScriptEnabled")
@Composable
internal fun AciWebBrowser(initialUrl: String, onExit: () -> Unit, onStartAgentRun: (String) -> Unit, controls: @Composable () -> Unit = {}) {
    val c = AllternitTheme.colors
    var urlText by remember { mutableStateOf(initialUrl) }
    var loading by remember { mutableStateOf(false) }
    var progress by remember { mutableFloatStateOf(0f) }
    var canBack by remember { mutableStateOf(false) }
    var canForward by remember { mutableStateOf(false) }
    var web by remember { mutableStateOf<WebView?>(null) }
    var chatOpen by remember { mutableStateOf(false) }
    var task by remember { mutableStateOf("") }
    var runError by remember { mutableStateOf<String?>(null) }
    BackHandler { if (web?.canGoBack() == true) web?.goBack() else onExit() }
    Column(Modifier.fillMaxSize().background(c.bgPrimary).testTag("aciBrowser")) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            Box(Modifier.size(32.dp).clip(CircleShape).clickable(onClickLabel = "Back") { onExit() }.testTag("aciBrowserExit"), contentAlignment = Alignment.Center) {
                Icon(painterResource(DesignR.drawable.ph_caret_left), null, tint = c.textSecondary, modifier = Modifier.size(16.dp))
            }
            Row(Modifier.weight(1f).height(36.dp).clip(RoundedCornerShape(8.dp)).background(c.bgSecondary).border(1.dp, c.borderSubtle, RoundedCornerShape(8.dp))
                .padding(horizontal = 10.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                Icon(painterResource(DesignR.drawable.ph_magnifying_glass), null, tint = c.textSecondary, modifier = Modifier.size(12.dp))
                BasicTextField(urlText, { urlText = it }, singleLine = true, textStyle = TextStyle(color = c.textPrimary, fontSize = 14.sp), cursorBrush = SolidColor(c.textPrimary),
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go),
                    keyboardActions = KeyboardActions(onGo = { web?.loadUrl(AciWebInput.resolve(urlText)) }),
                    modifier = Modifier.weight(1f).testTag("aciBrowserUrl"))
                if (loading) CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 1.5.dp)
            }
        }
        Box(Modifier.fillMaxWidth().height(2.dp)) {
            if (loading) Box(Modifier.fillMaxWidth(progress).height(2.dp).background(c.accentBrowser))
        }
        AndroidView(
            factory = { ctx ->
                WebView(ctx).apply {
                    settings.javaScriptEnabled = true
                    settings.domStorageEnabled = true
                    webViewClient = object : WebViewClient() {
                        override fun onPageStarted(view: WebView, url: String?, favicon: Bitmap?) {
                            loading = true
                            url?.let { urlText = it }
                        }
                        override fun onPageFinished(view: WebView, url: String?) {
                            loading = false
                            canBack = view.canGoBack()
                            canForward = view.canGoForward()
                            url?.let { urlText = it }
                            // ACI home's Browser card shows the last page (Shell IA 12-04 A5).
                            url?.let { AciBrowserRecent.record(view.context, it, view.title) }
                        }
                        override fun doUpdateVisitedHistory(view: WebView, url: String?, isReload: Boolean) {
                            canBack = view.canGoBack()
                            canForward = view.canGoForward()
                        }
                    }
                    webChromeClient = object : WebChromeClient() {
                        override fun onProgressChanged(view: WebView, newProgress: Int) {
                            progress = newProgress / 100f
                        }
                    }
                    loadUrl(initialUrl)
                    web = this
                }
            },
            onRelease = { it.destroy() },
            modifier = Modifier.weight(1f).fillMaxWidth(),
        )
        controls()
        Row(Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            NavArrow(DesignR.drawable.ph_caret_left, "Back", canBack, "aciBrowserBack") { web?.goBack() }
            Box(Modifier.width(44.dp).height(36.dp).clickable(enabled = canForward, onClickLabel = "Forward") { web?.goForward() }.testTag("aciBrowserForward"), contentAlignment = Alignment.Center) {
                Icon(painterResource(DesignR.drawable.ph_arrow_right), null, tint = if (canForward) c.accentBrowser else c.textSecondary.copy(alpha = 0.4f), modifier = Modifier.size(16.dp))
            }
            Spacer(Modifier.weight(1f))
            Row(Modifier.clip(RoundedCornerShape(8.dp)).background(c.accentBrowser.copy(alpha = 0.14f)).border(1.dp, c.accentBrowser.copy(alpha = 0.35f), RoundedCornerShape(8.dp))
                .clickable { chatOpen = true }.padding(horizontal = 12.dp, vertical = 6.dp).testTag("aciExtensionChat"),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                Icon(painterResource(DesignR.drawable.ph_puzzle_piece), null, tint = c.accentBrowser, modifier = Modifier.size(14.dp))
                Text("Extension Chat", color = c.accentBrowser, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
            }
            Spacer(Modifier.weight(1f))
        }
    }
    if (chatOpen) {
        ModalBottomSheet(onDismissRequest = { chatOpen = false }, containerColor = c.bgPrimary) {
            Column(Modifier.padding(horizontal = 20.dp).padding(bottom = 24.dp).testTag("aciExtensionSheet"), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text("What should the Computer Agent do?", color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
                Text("Describe a page automation task, and the agent will run ACI to automate this browser tab.", color = c.textSecondary, fontSize = 13.sp)
                Text("Suggested Tasks", color = c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
                listOf("Extract page contact details", "Find all links on this page", "Search for specific tutorials", "Auto-fill dummy data on this form").forEach { s ->
                    Text(s, color = c.textPrimary, fontSize = 13.sp, modifier = Modifier.fillMaxWidth().clip(RoundedCornerShape(8.dp)).background(c.bgSecondary)
                        .border(1.dp, c.borderSubtle, RoundedCornerShape(8.dp)).clickable { task = s }.padding(10.dp))
                }
                Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(c.bgSecondary).border(1.dp, c.borderSubtle, RoundedCornerShape(10.dp)).padding(start = 12.dp, end = 6.dp, top = 6.dp, bottom = 6.dp),
                    verticalAlignment = Alignment.CenterVertically) {
                    Box(Modifier.weight(1f)) {
                        if (task.isEmpty()) Text("Describe task for the browser agent...", color = c.textTertiary, fontSize = 14.sp)
                        BasicTextField(task, { task = it }, textStyle = TextStyle(color = c.textPrimary, fontSize = 14.sp), cursorBrush = SolidColor(c.textPrimary), modifier = Modifier.fillMaxWidth().testTag("aciExtensionInput"))
                    }
                    Box(Modifier.size(32.dp).clip(CircleShape).background(if (task.isBlank()) c.fillNeutral else c.accentBrowser)
                        .clickable(enabled = task.isNotBlank(), onClickLabel = "Start agent run") {
                            val goal = task.trim()
                            chatOpen = false
                            task = ""
                            onStartAgentRun(goal)
                        }.testTag("aciExtensionSend"), contentAlignment = Alignment.Center) {
                        Icon(painterResource(DesignR.drawable.ph_arrow_up), null, tint = Color.White, modifier = Modifier.size(16.dp))
                    }
                }
            }
        }
    }
    runError?.let { msg ->
        AlertDialog(onDismissRequest = { runError = null }, confirmButton = { TextButton({ runError = null }) { Text("OK") } },
            title = { Text("Couldn't start the run") }, text = { Text(msg) })
    }
}

@Composable
private fun NavArrow(icon: Int, label: String, enabled: Boolean, tag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Box(Modifier.width(44.dp).height(36.dp).clickable(enabled = enabled, onClickLabel = label) { onClick() }.testTag(tag), contentAlignment = Alignment.Center) {
        Icon(painterResource(icon), null, tint = if (enabled) c.accentBrowser else c.textSecondary.copy(alpha = 0.4f), modifier = Modifier.size(16.dp))
    }
}
