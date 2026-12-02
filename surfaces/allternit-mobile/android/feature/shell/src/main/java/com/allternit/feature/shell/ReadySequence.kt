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
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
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
    private val snooze: suspend (String) -> String?,
    private val dismiss: suspend (String) -> String?,
    /** Fires once per sequence, as it starts to glide home. */
    private val onGlide: (answeredAny: Boolean, skipped: Int) -> Unit = { _, _ -> },
    var haptic: (Haptics.Kind) -> Unit = {},
) {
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

    /** Answer on the row below the card (the item's primary action). */
    suspend fun answer() {
        val current = item ?: return
        if (busy || current.approveInline == false) return
        busy = true
        error = null
        try {
            val failure = approve(current.id, current.contentHash).failure
            // A 409 = the item changed since it was drafted; say so and let the person skip it.
            if (failure != null) error = failure else cardAnswered(index, settle = false)
        } finally {
            busy = false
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
                val out = approve(current.id, action.contentHash ?: current.contentHash)
                if (out.failure != null) throw IllegalStateException(out.failure)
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

@Composable
private fun ReadyCard(item: InboxItem, model: ReadySequenceModel, backend: ChatBackend) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val scope = rememberCoroutineScope()
    val shape = RoundedCornerShape(18.dp)
    val canAnswer = !model.busy && item.approveInline != false
    Column(
        Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(c.bgPrimary)
            .border(1.dp, c.borderStrong.copy(alpha = 0.4f), shape)
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        val card = item.card
        if (card != null) {
            com.allternit.feature.chat.AnswerEnvelopeCard(card, backend, sequenceCardKey(item))
        } else {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(item.person?.let { "${item.botName} · $it" } ?: item.botName, color = c.textSecondary, fontSize = 12.sp)
                Text(item.summary, color = c.textPrimary, fontSize = 14.sp)
            }
        }
        model.error?.let { Text(it, color = c.textSecondary, fontSize = 12.5.sp, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite }.testTag("readyError")) }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            Box(
                Modifier
                    .heightIn(min = 44.dp)
                    .clip(CircleShape)
                    .background(c.textPrimary.copy(alpha = if (canAnswer) 1f else 0.5f))
                    .clickable(enabled = canAnswer, role = Role.Button) {
                        Haptics.perform(view, Haptics.Kind.Tap)
                        scope.launch {
                            model.answer()
                            if (model.error == null) Haptics.perform(view, Haptics.Kind.Success)
                        }
                    }
                    .padding(horizontal = 16.dp)
                    .testTag("readyAnswer"),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    if (item.primaryAction == "approve" && item.primaryLabel.isNotBlank()) item.primaryLabel else "Approve",
                    color = c.bgPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium,
                )
            }
            Box(
                Modifier
                    .heightIn(min = 44.dp)
                    .clip(CircleShape)
                    .clickable(enabled = !model.busy, role = Role.Button) {
                        Haptics.perform(view, Haptics.Kind.Tap)
                        model.skip()
                    }
                    .padding(horizontal = 12.dp)
                    .testTag("readySkip"),
                contentAlignment = Alignment.Center,
            ) { Text("Skip", color = c.textSecondary, fontSize = 14.sp, fontWeight = FontWeight.Medium) }
        }
    }
}
