package com.allternit.feature.shell

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.Crossfade
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.Text
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.TextStyle
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.LifecycleOwner
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.Haptics
import com.allternit.feature.chat.AnswerCardHooks
import com.allternit.feature.chat.ChatBackend
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

// -----------------------------------------------------------------------------
// "Ready for you" in the new-chat state (OpenUI channels step 23; iOS ReadySequenceView, the web's ReadyForYou.tsx).
// The ready scan drafts things ahead. When the person opens a new chat and `count > 0 && newestSeq > seenSeq`, the
// cards come one at a time ("1 of 3 ready for you"), Answer or Skip. When everything is answered or skipped the
// seen marker is posted, "All caught up" holds, then the section glides away and the greeting follows it home.
// After a skip the seen marker still moves, so the sequence returns only when something newer arrives; the skipped
// items stay in Inbox and its badge pulses once. No new tab: this lives inside the chat's empty state.
// -----------------------------------------------------------------------------

/** The web's launchScreenLayout.ts timing, as on iOS. */
internal object ReadyTiming {
    const val CAUGHT_FADE_MS = 150L
    const val CAUGHT_HOLD_MS = 700L
    /** A card button answered the card; the next one arrives after this. */
    const val CARD_SETTLE_MS = 600L
    /** The web's glide spring (stiffness 420, damping 38, mass 1): damping ratio 38 / (2 * sqrt(420)). */
    const val GLIDE_DAMPING = 0.927f
    const val GLIDE_STIFFNESS = 420f
}

internal enum class ReadyPhase { Idle, Feed, Caught, Home }

/**
 * Ready sequence to the drawer: the glide asks the shell to refresh the Inbox, then the badge pulses once, but only
 * when something was skipped (only "later" or Skip counts as skipped).
 */
internal object ReadySignals {
    var refreshTick by mutableIntStateOf(0)
        private set
    var badgePulse by mutableIntStateOf(0)
        private set
    private var pendingPulse = false

    fun glided(skipped: Int) {
        pendingPulse = skipped > 0
        refreshTick += 1
    }

    /** The shell refreshed the Inbox after a glide. */
    fun refreshed() {
        if (pendingPulse) {
            pendingPulse = false
            badgePulse += 1
        }
    }
}

internal fun sequenceCardKey(item: InboxItem): String = "ready-seq:" + item.id

/**
 * The sequence's state machine. Pure of Android: the calls are injected, so the rules are unit tested
 * (ReadySequenceTest). [scope] runs the settle and glide timers and the seen post.
 */
internal class ReadySequenceModel(
    private val scope: CoroutineScope,
    private val fetch: suspend () -> ReadyInbox?,
    private val markSeen: suspend (Int) -> Unit,
    /** (id, contentHash) -> failure null when done, else the plain reason (a 409 reads "changed since drafted"). */
    private val approve: suspend (String, String?) -> ApproveOutcome,
    /** Deny (approve cards), pinned by the content hash: a 409 sets [ApproveOutcome.conflict]. */
    private val deny: suspend (String, String?) -> ApproveOutcome,
    /** Reply card: (bot thread id, text) goes to the bot thread; failure null = sent. */
    private val reply: suspend (String, String) -> String?,
    /** Resolve card: (kernel request id, approve) goes through the kernel resolve route; failure null = done. */
    private val resolve: suspend (String, Boolean) -> String?,
    private val snooze: suspend (String) -> String?,
    private val dismiss: suspend (String) -> String?,
    /** Fires once per sequence, as it starts to glide home. */
    private val onGlide: (answeredAny: Boolean, skipped: Int) -> Unit = { _, _ -> },
    var haptic: (Haptics.Kind) -> Unit = {},
) {
    /** Open card: shows the item in Inbox (set by the host; the sequence moves on). */
    var openItem: (InboxItem) -> Unit = {}

    var phase by mutableStateOf(ReadyPhase.Idle)
        private set
    var queue by mutableStateOf<List<InboxItem>>(emptyList())
        private set
    var index by mutableIntStateOf(0)
        private set
    var busy by mutableStateOf(false)
        private set
    var error by mutableStateOf<String?>(null)
        private set

    var answered = 0
        private set
    var skipped = 0
        private set
    private var newestSeq = 0
    /** The newest seq already shown in this process (guards a failed seen post). */
    private var shownSeq = 0
    private var finished = false
    private var settleJob: Job? = null
    private var glideJob: Job? = null

    val item: InboxItem? get() = if (phase == ReadyPhase.Feed && index < queue.size) queue[index] else null
    val total: Int get() = queue.size
    val isShowing: Boolean get() = phase == ReadyPhase.Feed || phase == ReadyPhase.Caught

    /**
     * Starts the sequence if the show rule passes. A running or finished sequence is never reshuffled; a newer
     * `newestSeq` starts a fresh one.
     */
    suspend fun load() {
        if (phase != ReadyPhase.Idle && phase != ReadyPhase.Home) return
        val ready = fetch() ?: return
        if (!shouldShow(ready.counts) || ready.counts.newestSeq <= shownSeq) return
        val items = queueFrom(ready.items)
        if (items.isEmpty() || (phase != ReadyPhase.Idle && phase != ReadyPhase.Home)) return
        newestSeq = ready.counts.newestSeq
        shownSeq = newestSeq
        queue = items
        index = 0
        answered = 0
        skipped = 0
        error = null
        finished = false
        phase = ReadyPhase.Feed
    }

    // MARK: Moves

    /**
     * Answer on the row below the card, by the item's `readyAnswer`: approve sends the content hash, resolve goes
     * through the kernel route. Reply and open cards have their own buttons.
     */
    suspend fun answer() {
        val current = item ?: return
        if (busy || current.approveInline == false) return
        when (current.answerKind) {
            ReadyAnswerKind.Approve -> if (current.approvesInline) perform(current) { approve(current.id, current.contentHash) }
            ReadyAnswerKind.Resolve -> {
                val kernel = current.kernel ?: return
                perform(current) { ApproveOutcome(resolve(kernel.requestId, true)) }
            }
            ReadyAnswerKind.Reply, ReadyAnswerKind.Open -> return
        }
    }

    /** Deny (approve and resolve cards): the item is answered and the next card arrives. */
    suspend fun denyCurrent() {
        val current = item ?: return
        if (busy) return
        when (current.answerKind) {
            ReadyAnswerKind.Approve -> perform(current) { deny(current.id, current.contentHash) }
            ReadyAnswerKind.Resolve -> {
                val kernel = current.kernel ?: return
                perform(current) { ApproveOutcome(resolve(kernel.requestId, false)) }
            }
            ReadyAnswerKind.Reply, ReadyAnswerKind.Open -> return
        }
    }

    /** Reply card: the text goes to the bot thread. */
    suspend fun sendReply(text: String) {
        val current = item ?: return
        val thread = current.threadId ?: return
        val body = text.trim()
        if (busy || current.answerKind != ReadyAnswerKind.Reply || body.isEmpty()) return
        perform(current) { ApproveOutcome(reply(thread, body)) }
    }

    /** Open card: opens the item in Inbox and the sequence moves on. */
    fun openCurrent() {
        val current = item ?: return
        if (busy) return
        openItem(current)
        cardAnswered(index, settle = false)
    }

    /** The card whose send was decided before or has no clear outcome: its message stays and only Skip moves on. */
    private var closed: Pair<String, String>? = null

    private suspend fun perform(current: InboxItem, call: suspend () -> ApproveOutcome) {
        closed?.takeIf { it.first == current.id }?.let { error = it.second; return }
        busy = true
        error = null
        try {
            val out = call()
            when {
                // A 409 = the item changed after it was drafted: reload the card.
                out.conflict -> reloadCurrent(current)
                out.failure != null -> {
                    error = out.failure
                    if (out.closed) closed = current.id to out.failure
                }
                else -> cardAnswered(index, settle = false)
            }
        } finally {
            busy = false
        }
    }

    /** The item changed (409). Show the fresh card; a card that is gone leaves the queue. */
    private suspend fun reloadCurrent(stale: InboxItem) {
        val fresh = fetch()?.items?.firstOrNull { it.id == stale.id && it.isReady }
        if (index >= queue.size || queue[index].id != stale.id) return
        if (fresh != null) {
            queue = queue.toMutableList().also { it[index] = fresh }
            error = "This changed after it was drafted. Check it again."
        } else {
            queue = queue.filterIndexed { i, _ -> i != index }
            error = null
            if (index >= queue.size) finish(instant = false)
        }
    }

    fun skip() {
        if (busy || item == null) return
        skipped += 1
        error = null
        next(index)
    }

    /** "Go to home": skips the rest and glides at once. */
    fun goHome() {
        if (phase != ReadyPhase.Feed || finished) return
        skipped += queue.size - index
        finish(instant = true)
    }

    /** A card's own button answered it (Allow + write, or an inbox verb): the next card arrives after a short settle. */
    fun cardAnswered(from: Int, settle: Boolean = true) {
        answered += 1
        advance(from, settle)
    }

    /** Later (snooze) or dismiss from a card button: the item leaves the sequence. */
    fun cardMovedOn(from: Int, later: Boolean) {
        if (later) skipped += 1
        advance(from, settle = true)
    }

    private fun advance(from: Int, settle: Boolean) {
        settleJob?.cancel()
        if (!settle) { next(from); return }
        settleJob = scope.launch {
            delay(ReadyTiming.CARD_SETTLE_MS)
            next(from)
        }
    }

    /** A no-op if the sequence already moved on (a double press). */
    private fun next(from: Int) {
        if (finished || index != from) return
        if (from + 1 >= queue.size) finish(instant = false) else index = from + 1
    }

    private fun finish(instant: Boolean) {
        if (finished) return
        finished = true
        settleJob?.cancel()
        val seq = newestSeq
        scope.launch { markSeen(seq) }
        if (instant) { glide(); return }
        phase = ReadyPhase.Caught
        glideJob = scope.launch {
            delay(ReadyTiming.CAUGHT_FADE_MS + ReadyTiming.CAUGHT_HOLD_MS)
            glide()
        }
    }

    private fun glide() {
        if (phase == ReadyPhase.Home) return
        phase = ReadyPhase.Home
        onGlide(answered > 0, skipped)
    }

    // MARK: Card hooks

    /**
     * What the card on screen reaches (by its [sequenceCardKey]): approve pinned by the content hash, later = snooze,
     * dismiss. Null for any other card or when the sequence is not showing.
     */
    fun hooksFor(cardKey: String): AnswerCardHooks? {
        val current = item ?: return null
        if (sequenceCardKey(current) != cardKey) return null
        val from = index
        return AnswerCardHooks(
            approve = { action ->
                closed?.takeIf { it.first == current.id }?.let { throw IllegalStateException(it.second) }
                val out = approve(current.id, action.contentHash ?: current.contentHash)
                if (out.failure != null) {
                    if (out.closed) closed = current.id to out.failure
                    throw IllegalStateException(out.failure)
                }
                cardAnswered(from)
                out.answerLine
            },
            onInbox = { action ->
                scope.launch {
                    val later = action.role == "later"
                    val failure = if (later) snooze(current.id) else dismiss(current.id)
                    if (failure != null) {
                        error = failure
                    } else {
                        haptic(Haptics.Kind.Tap)
                        cardMovedOn(from, later)
                    }
                }
            },
        )
    }

    companion object {
        /** The show rule (CONTRACT.md section 7): something waits that was not shown yet. */
        fun shouldShow(counts: ReadyCounts?): Boolean = counts?.shouldShow ?: false

        /** The cards of the sequence: ready items only. */
        fun queueFrom(items: List<InboxItem>): List<InboxItem> = items.filter { it.isReady }
    }
}

// MARK: - View

/** The sequence plus its load triggers; ChatPage drops this above the greeting in the new-chat slot. */
@Composable
internal fun ReadySequenceHost(model: ReadySequenceModel, backend: ChatBackend) {
    val reduced = rememberReducedMotion()
    val view = LocalView.current
    val scope = rememberCoroutineScope()
    val owner = LocalContext.current as? LifecycleOwner
    model.haptic = { kind -> Haptics.perform(view, kind) }
    val context = LocalContext.current
    // Open: the item in Inbox, through the app's own inbox link (MainActivity routes allternit://inbox/<id>).
    model.openItem = { item ->
        runCatching {
            context.startActivity(
                android.content.Intent(android.content.Intent.ACTION_VIEW, android.net.Uri.parse("allternit://inbox/" + android.net.Uri.encode(item.id)))
                    .setPackage(context.packageName),
            )
        }
    }
    LaunchedEffect(model) { model.load() }
    // Back from another app: a newer draft may have arrived.
    DisposableEffect(owner, model) {
        val observer = LifecycleEventObserver { _, event -> if (event == Lifecycle.Event.ON_RESUME) scope.launch { model.load() } }
        owner?.lifecycle?.addObserver(observer)
        onDispose { owner?.lifecycle?.removeObserver(observer) }
    }
    // The glide: the section collapses on the web's spring and the greeting follows it up (reduced motion: a fade).
    AnimatedVisibility(
        visible = model.isShowing,
        enter = fadeIn(tween(if (reduced) 120 else 220)) + (if (reduced) androidx.compose.animation.EnterTransition.None else expandVertically(spring(ReadyTiming.GLIDE_DAMPING, ReadyTiming.GLIDE_STIFFNESS))),
        exit = fadeOut(tween(if (reduced) 120 else 150)) + (if (reduced) androidx.compose.animation.ExitTransition.None else shrinkVertically(spring(ReadyTiming.GLIDE_DAMPING, ReadyTiming.GLIDE_STIFFNESS))),
    ) {
        ReadySequenceView(model, backend, reduced)
    }
}

@Composable
private fun ReadySequenceView(model: ReadySequenceModel, backend: ChatBackend, reduced: Boolean) {
    val c = AllternitTheme.colors
    Column(
        Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp)
            .padding(bottom = 16.dp)
            .semantics { contentDescription = "Ready for you" }
            .testTag("readySequence"),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Crossfade(targetState = model.item, animationSpec = tween(if (reduced) 120 else 220), label = "readyCard") { item ->
            if (item != null) {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                        Text(
                            "${model.index + 1} of ${model.total} ready for you",
                            color = c.textSecondary,
                            fontSize = 13.sp,
                            modifier = Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite }.testTag("readyCounter"),
                        )
                        Box(
                            Modifier
                                .heightIn(min = 32.dp)
                                .clip(CircleShape)
                                .border(1.dp, c.borderStrong.copy(alpha = 0.6f), CircleShape)
                                .clickable(role = Role.Button) { model.goHome() }
                                .padding(horizontal = 12.dp)
                                .testTag("readyGoHome"),
                            contentAlignment = Alignment.Center,
                        ) { Text("Go to home", color = c.textSecondary, fontSize = 12.5.sp) }
                    }
                    ReadyCard(item, model, backend)
                }
            } else if (model.phase == ReadyPhase.Caught) {
                Row(
                    Modifier
                        .fillMaxWidth()
                        .padding(vertical = 24.dp)
                        .semantics { liveRegion = LiveRegionMode.Polite }
                        .testTag("readyCaughtUp"),
                    horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text("✓", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.clearAndSetSemantics {})
                    Text("All caught up", color = c.textSecondary, fontSize = 14.sp)
                }
            }
        }
    }
}

/**
 * One card per `readyAnswer` (Ready v2; iOS ReadyKindCard, the web's ReadyKindCard.tsx): approve (content, Approve /
 * Deny), reply (a reply box for a bot question), resolve (a kernel approval) and open (title, summary, Open). A v1
 * item is an approve card. The sequence owns the header and what happens after an answer.
 */
@Composable
private fun ReadyCard(item: InboxItem, model: ReadySequenceModel, backend: ChatBackend) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(18.dp)
    // A reply card needs its thread; without one it can only be opened.
    val kind = if (item.answerKind == ReadyAnswerKind.Reply && item.threadId == null) ReadyAnswerKind.Open else item.answerKind
    var text by remember(item.id) { mutableStateOf("") }
    val scope = rememberCoroutineScope()
    // D2-16j: a kernel approval (resolve card) is approved only after DeviceAuth.confirm; Deny stays a plain tap.
    val context = LocalContext.current
    var secure by rememberDeviceSecure()
    var authing by remember(item.id) { mutableStateOf(false) }
    var authCancelled by remember(item.id) { mutableStateOf(false) }
    fun approveKernel(kernel: InboxItem.ReadyKernel) {
        if (authing || !secure) return
        authing = true
        authCancelled = false
        confirmKernelApprove(context, KernelApproveAuth.reason(kernel.actionSummary, kernel.actionClass), item.botName.takeIf { it.isNotBlank() }) { result ->
            authing = false
            when (result) {
                // The card must still be the one on screen; the model's answer() resolves the current item.
                KernelAuthResult.Passed -> if (model.item?.id == item.id) scope.launch { model.answer() }
                KernelAuthResult.Cancelled -> authCancelled = true
                KernelAuthResult.NoLock -> secure = false
            }
        }
    }
    Column(
        Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(c.bgPrimary)
            .border(1.dp, c.borderStrong.copy(alpha = 0.4f), shape)
            .padding(16.dp)
            .testTag("readyKind-" + kind.name.lowercase()),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        val card = item.card
        if (item.kind == "ready_action" && card != null) {
            com.allternit.feature.chat.AnswerEnvelopeCard(card, backend, sequenceCardKey(item))
        } else {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(item.person?.let { "${item.botName} · $it" } ?: item.botName, color = c.textSecondary, fontSize = 12.sp)
                val kernel = item.kernel
                if (kernel != null) {
                    Text(kernel.actionSummary ?: item.summary, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium)
                    val line = listOfNotNull(
                        kernel.actionClass?.replace('_', ' ')?.replaceFirstChar { it.uppercase() },
                        if (kernel.humanOnly) "only you can approve" else null,
                    ).joinToString(" · ")
                    if (line.isNotEmpty()) Text(line, color = c.textSecondary, fontSize = 12.sp)
                } else {
                    Text(item.summary, color = c.textPrimary, fontSize = 14.sp)
                }
                val body = item.text
                if (!body.isNullOrEmpty() && body != item.summary) {
                    Text(
                        body, color = c.textSecondary, fontSize = 13.sp,
                        modifier = Modifier
                            .padding(top = 4.dp)
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(12.dp))
                            .background(c.textPrimary.copy(alpha = 0.05f))
                            .padding(horizontal = 12.dp, vertical = 8.dp),
                    )
                }
            }
        }
        if (kind == ReadyAnswerKind.Reply) {
            val box = RoundedCornerShape(12.dp)
            BasicTextField(
                value = text,
                onValueChange = { text = it },
                enabled = !model.busy,
                textStyle = TextStyle(color = c.textPrimary, fontSize = 14.sp),
                cursorBrush = SolidColor(c.textPrimary),
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 44.dp)
                    .clip(box)
                    .border(1.dp, c.borderStrong.copy(alpha = 0.6f), box)
                    .padding(horizontal = 12.dp, vertical = 10.dp)
                    .semantics { contentDescription = "Your reply" }
                    .testTag("readyReplyBox"),
                decorationBox = { inner ->
                    Box {
                        if (text.isEmpty()) Text("Reply", color = c.textSecondary, fontSize = 14.sp)
                        inner()
                    }
                },
            )
        }
        model.error?.let { Text(it, color = c.textSecondary, fontSize = 12.5.sp, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite }.testTag("readyError")) }
        if (kind == ReadyAnswerKind.Resolve && item.kernel != null) {
            when {
                !secure -> Text(KernelApproveAuth.NO_LOCK, color = c.textSecondary, fontSize = 12.5.sp, modifier = Modifier.testTag("readyNoScreenLock"))
                authCancelled -> Text(KernelApproveAuth.CANCELLED, color = c.textSecondary, fontSize = 12.5.sp, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite }.testTag("readyAuthCancelled"))
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            val inline = item.approveInline != false
            when (kind) {
                ReadyAnswerKind.Reply -> ReadyPrimaryButton("Send", enabled = !model.busy && text.isNotBlank(), tag = "readyAnswer") {
                    val t = text
                    scope.launch { model.sendReply(t) }
                }
                ReadyAnswerKind.Resolve ->
                    if (item.kernel == null) ReadyPrimaryButton("Open", !model.busy, "readyAnswer") { model.openCurrent() }
                    else {
                        val kernel = item.kernel
                        ReadyPrimaryButton(if (authing) "Approving…" else "Approve", !model.busy && inline && secure && !authing, "readyAnswer") { approveKernel(kernel) }
                        ReadyQuietButton("Deny", !model.busy && !authing, "readyDeny") { scope.launch { model.denyCurrent() } }
                    }
                ReadyAnswerKind.Approve ->
                    if (item.approvesInline) {
                        ReadyPrimaryButton(
                            if (item.primaryAction == "approve" && item.primaryLabel.isNotBlank()) item.primaryLabel else "Approve",
                            !model.busy, "readyAnswer",
                        ) { scope.launch { model.answer() } }
                        ReadyQuietButton(
                            when (item.kind) { "email_draft" -> "Don't send"; "suggestion" -> "Not now"; else -> "Deny" },
                            !model.busy, "readyDeny",
                        ) { scope.launch { model.denyCurrent() } }
                    } else ReadyPrimaryButton("Open", !model.busy, "readyAnswer") { model.openCurrent() }
                ReadyAnswerKind.Open -> ReadyPrimaryButton("Open", !model.busy, "readyAnswer") { model.openCurrent() }
            }
            ReadyQuietButton("Skip", !model.busy, "readySkip") { model.skip() }
        }
    }
}

@Composable
private fun ReadyPrimaryButton(label: String, enabled: Boolean, tag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    Box(
        Modifier
            .heightIn(min = 44.dp)
            .clip(CircleShape)
            .background(c.textPrimary.copy(alpha = if (enabled) 1f else 0.5f))
            .clickable(enabled = enabled, role = Role.Button) {
                Haptics.perform(view, Haptics.Kind.Tap)
                onClick()
            }
            .padding(horizontal = 16.dp)
            .testTag(tag),
        contentAlignment = Alignment.Center,
    ) { Text(label, color = c.bgPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium) }
}

@Composable
private fun ReadyQuietButton(label: String, enabled: Boolean, tag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    Box(
        Modifier
            .heightIn(min = 44.dp)
            .clip(CircleShape)
            .clickable(enabled = enabled, role = Role.Button) {
                Haptics.perform(view, Haptics.Kind.Tap)
                onClick()
            }
            .padding(horizontal = 12.dp)
            .testTag(tag),
        contentAlignment = Alignment.Center,
    ) { Text(label, color = c.textSecondary, fontSize = 14.sp, fontWeight = FontWeight.Medium) }
}
