package com.allternit.feature.chat.voice

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.os.Build
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.EnterTransition
import androidx.compose.animation.ExitTransition
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearOutSlowInEasing
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.layout.requiredSize
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import com.allternit.core.design.AllternitSerif
import com.allternit.core.design.AllternitStatic
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.spring
import androidx.compose.animation.EnterExitState
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.semantics.clearAndSetSemantics
import com.allternit.core.design.ThinkingOrb
import com.allternit.core.design.ThinkingOrbSize
import com.allternit.core.design.ThinkingOrbState
import com.allternit.core.design.AllternitRadii
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.Haptics
import com.allternit.core.design.R as DesignR
import com.allternit.feature.chat.ChatSendRequest
import com.allternit.feature.chat.ChatViewModel
import com.allternit.feature.chat.MessageRecord
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import com.allternit.feature.chat.ChatBackend
import com.allternit.feature.chat.RuntimeCall
import com.allternit.feature.chat.NoComputerException

/** iOS VoiceSummary: the feed's "Voice chat ended · Ns" card. */
data class VoiceSummary(val durationSeconds: Int, val endedAt: Long = System.currentTimeMillis()) {
    val formattedDuration: String
        get() {
            val m = durationSeconds / 60
            val s = durationSeconds % 60
            return if (m > 0) (if (s > 0) "${m}m ${s}s" else "${m}m") else "${s}s"
        }
}

/** iOS VoiceModeViewModel.TurnState. */
enum class TurnState { Idle, Listening, Thinking, Speaking }

/**
 * iOS VoiceModeViewModel on its system path: on-device recognition ([Dictation]) → the transcript goes
 * through the normal chat send (the conversation stays in the text thread) → the streamed reply is
 * read aloud sentence by sentence ([Speaker]) → back to listening (hands free) or idle (push to talk).
 *
 * Gap run GS-D: the engines come from [VoiceEngines.choose] (iOS VoiceRouter): the person's own OpenAI key
 * (Realtime listening + OpenAI speech) or ElevenLabs key (ElevenLabs speech), else the phone's recognizer and voice.
 * "On this device" runs the sherpa-onnx engine (LocalVoice.kt) when its native library loads ([DeviceVoice]);
 * the first session downloads the listening pack with progress in the status line, as iOS.
 */
class VoiceModeViewModel(
    private val context: Context,
    private val chat: ChatViewModel,
    private val runtimeModelId: String?,
    private val effort: String?,
    private val dictation: VoiceListener,
    private val speaker: ReplySpeaker,
    /** iOS engineLabel: null on the system recognizer path. */
    val engineLabel: String? = null,
    /** Why the chosen route fell back (iOS VoiceRouter.fallbackNotice). */
    private val notice: String? = null,
) {
    var guideNext by mutableStateOf(false)
    var state by mutableStateOf(TurnState.Idle)
        private set
    var liveTranscript by mutableStateOf("")
    var replyText by mutableStateOf("")
        private set
    var isMuted by mutableStateOf(false)
        private set
    var statusLine by mutableStateOf<String?>(null)
        private set
    private var packLine: String? = null
    val isConnecting: Boolean = false

    private var replyMessageId: String? = null
    private var isActive = false

    // Allternit Live: while a run works, the call view follows it, a final turn steers it, tool lines and result cards
    // come from its envelope. With no run, nothing here changes and a turn is a normal chat send.
    private val liveClient = LiveRunClient(chat.backend)
    private val liveScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    var liveRun by mutableStateOf<LiveRunView?>(null)
        private set
    /** Your steers and the run's tool lines, oldest first (the last few show above the composer). */
    var liveLines by mutableStateOf<List<LiveLine>>(emptyList())
        private set
    private var spokenAgentLine: String? = null
    val liveActive: Boolean get() = liveRun?.isTerminal == false
    /** True while the agent has the floor: the deck turns warm. */
    val agentTalking: Boolean get() = state == TurnState.Speaking || state == TurnState.Thinking
    private var suppressNextDictationEnd = false
    private val failures = ListenFailures()
    private var retry: Job? = null
    private var startedAt = System.currentTimeMillis()
    private val audio = context.getSystemService(Context.AUDIO_SERVICE) as AudioManager
    private var focusRequest: AudioFocusRequest? = null

    val isPushToTalk: Boolean get() = VoicePrefs.interactionMode == VoiceInteractionMode.PushToTalk
    val canInterrupt: Boolean get() = state == TurnState.Thinking || state == TurnState.Speaking

    /** The on-phone engine's pack download line ("Downloading the voice model… 42%"), iOS statusLine + modelProgress. */
    fun packStatus(line: String?) {
        if (line != null) { statusLine = line; packLine = line }
        else if (statusLine != null && statusLine == packLine) statusLine = notice
    }

    fun begin() {
        startedAt = System.currentTimeMillis()
        isActive = true
        statusLine = notice
        requestFocus()
        if (!hasMicPermission(context)) {
            statusLine = "Microphone access is off. Turn it on in Settings › Apps › Allternit."
            state = TurnState.Idle
            return
        }
        if (VoicePrefs.interactionMode == VoiceInteractionMode.HandsFree) startListening() else state = TurnState.Idle
    }

    /** X: tears down audio, returns the length in seconds for the summary card. */
    fun endSession(): Int {
        isActive = false
        suppressNextDictationEnd = true
        dictation.stop()
        speaker.stop()
        abandonFocus()
        liveScope.cancel()
        return maxOf(1, ((System.currentTimeMillis() - startedAt) / 1000).toInt())
    }

    fun toggleMute() {
        isMuted = !isMuted
        retry?.cancel()
        failures.reset()
        if (isMuted) guideNext = false
        if (isMuted) {
            // Only a running listen reports its end; a flag left over would swallow the next turn.
            suppressNextDictationEnd = dictation.isRecording
            liveTranscript = ""
            dictation.stop()
            speaker.stop()
            if (state == TurnState.Listening || state == TurnState.Speaking) state = TurnState.Idle
        } else if (isActive && state == TurnState.Idle && !isPushToTalk) {
            startListening()
        }
    }

    /** Tap to interrupt: speaking stops playback, thinking aborts the stream; then the next turn. */
    fun interrupt() {
        if (!isActive) return
        when (state) {
            TurnState.Speaking -> { speaker.stop(); replyMessageId = null; advanceAfterSpeech() }
            TurnState.Thinking -> { chat.stopStreaming(); replyMessageId = null; advanceAfterSpeech() }
            else -> {}
        }
    }

    fun pressBegan() {
        if (!isActive || !isPushToTalk || isMuted) return
        if (state == TurnState.Idle || state == TurnState.Listening) startListening()
    }

    fun pressEnded() {
        if (!isActive || !isPushToTalk) return
        dictation.stop()
    }

    fun dictationEnded() {
        if (!isActive) return
        if (suppressNextDictationEnd) { suppressNextDictationEnd = false; return }
        val transcript = dictation.transcript.trim()
        val error = dictation.errorMessage
        if (transcript.isEmpty() && error != null) { listenFailed(error); return }
        failures.reset()
        if (transcript.isEmpty()) {
            if (!isPushToTalk && !isMuted && state == TurnState.Listening) startListening()
            else if (state == TurnState.Listening) state = TurnState.Idle
            return
        }
        sendTurn(transcript)
    }

    fun dictationFailed(message: String) {
        // The words before the error were sent: the reply goes on.
        if (!isActive || (state != TurnState.Listening && state != TurnState.Idle)) return
        statusLine = message
        state = TurnState.Idle
    }

    /** The recognizer broke before any words: say why, and when hands free try again a few times, never at once. */
    private fun listenFailed(message: String) {
        val listening = state == TurnState.Listening
        dictationFailed(message)
        if (!listening || isPushToTalk || isMuted) return
        val wait = failures.next() ?: return
        retry?.cancel()
        retry = liveScope.launch {
            delay(wait)
            if (isActive && state == TurnState.Idle && !isMuted && !isPushToTalk) startListening(keepMessage = true)
        }
    }

    fun replyUpdated(messages: List<MessageRecord>) {
        val id = replyMessageId ?: return
        if (!isActive) return
        val reply = messages.firstOrNull { it.id == id } ?: return
        if (state != TurnState.Thinking && state != TurnState.Speaking) return
        replyText = reply.content
        reply.error?.let {
            statusLine = it.title
            speaker.stop()
            state = TurnState.Idle
            replyMessageId = null
            return
        }
        if (reply.isStreaming || state != TurnState.Thinking) return
        replyMessageId = null
        if (isMuted || reply.content.isBlank()) { advanceAfterSpeech(); return }
        state = TurnState.Speaking
        sentences(reply.content).forEach { speaker.speakChunk(it) }
        if (!speaker.isSpeaking) advanceAfterSpeech()
    }

    fun speakerFinished() {
        if (!isActive || state != TurnState.Speaking) return
        advanceAfterSpeech()
    }

    /** [keepMessage]: a retry leaves the last error on screen until something is heard. */
    private fun startListening(keepMessage: Boolean = false) {
        if (isMuted) return
        retry?.cancel()
        if (!keepMessage) statusLine = null
        liveTranscript = ""
        state = TurnState.Listening
        dictation.start()
        // It could not start at all. The same message as last time would not reach dictationFailed by itself.
        if (!dictation.isRecording) dictation.errorMessage?.let { dictationFailed(it) }
    }

    private fun sendTurn(transcript: String) {
        liveTranscript = ""
        replyText = ""
        statusLine = null
        // A final turn during a run is a steer, never a new run (CONTRACT section 2.2).
        liveRun?.takeIf { !it.isTerminal }?.let { run -> steerRun(run.runId, transcript); return }
        state = TurnState.Thinking
        val message = if (guideNext) "Guide me on the selected screen. Point out the control if available and explain it aloud. Do not act for me or request more access. " + transcript else transcript
        guideNext = false
        chat.send(ChatSendRequest(text = message, runtimeModelId = runtimeModelId, effort = effort))
        replyMessageId = chat.messages.lastOrNull { it.role == "assistant" }?.id
        if (replyMessageId == null) {
            statusLine = "Couldn't start the reply stream."
            state = TurnState.Idle
        }
    }

    private fun steerRun(runId: String, text: String) {
        liveLines = (liveLines + LiveLine(true, text)).takeLast(LIVE_LINES_KEPT)
        state = TurnState.Thinking
        liveScope.launch {
            val ok = liveClient.steer(runId, text)
            if (!this@VoiceModeViewModel.isActive) return@launch
            if (!ok) statusLine = "Couldn't reach the run. Say it again to retry."
            // The agent's answer comes back on the run's voice line; until then the call keeps listening.
            if (state == TurnState.Thinking) advanceAfterSpeech()
        }
    }

    /** Stop for the whole run (every actor). The island's Stop and the deck's Stop both land here. */
    fun stopRun() {
        val run = liveRun ?: return
        liveScope.launch { if (!liveClient.stop(run.runId)) statusLine = "Couldn't stop the run. Try Stop again." }
    }

    fun answerNeedsYou(item: LiveNeedsYou, action: String) {
        val run = liveRun ?: return
        liveScope.launch { if (!liveClient.answer(run.runId, item.id, action)) statusLine = "Couldn't send that answer. Try again." }
    }

    fun resultAction(result: LiveResult, action: String) {
        val run = liveRun ?: return
        liveScope.launch { if (!liveClient.resultAction(run.runId, result.id, action)) statusLine = "Couldn't do that. Try again." }
    }

    /** A `live.run.changed` for this chat. Follows one run at a time; ignores another thread's runs. */
    fun liveChanged(run: LiveRunView) {
        if (!isActive) return
        val mine = chat.currentSessionId
        if (run.threadId != null && mine != null && run.threadId != mine) return
        val cur = liveRun
        if (cur != null && cur.runId != run.runId && !cur.isTerminal) return
        if (cur?.runId != run.runId) liveLines = emptyList()
        liveRun = run
        val seen = liveLines.filter { !it.you }.map { it.text }.toSet()
        val fresh = run.toolTexts().filter { it !in seen }
        if (fresh.isNotEmpty()) liveLines = (liveLines + fresh.map { LiveLine(false, it) }).takeLast(LIVE_LINES_KEPT)
        run.summary?.takeIf { run.isTerminal && it !in seen }?.let { liveLines = (liveLines + LiveLine(false, it)).takeLast(LIVE_LINES_KEPT) }
        // The agent's spoken line: read it aloud once (never while you hold the floor or are muted).
        val line = run.lastText?.takeIf { run.lastWho == "agent" && it.isNotBlank() }
        if (line != null && line != spokenAgentLine && !isMuted && state != TurnState.Listening) {
            spokenAgentLine = line
            state = TurnState.Speaking
            sentences(line).forEach { speaker.speakChunk(it) }
            if (!speaker.isSpeaking) advanceAfterSpeech()
        }
    }

    /** Runs while the session lives: the run already going, then every change. Retries quietly; ends on no computer. */
    suspend fun followLive() {
        runCatching { liveClient.active().firstOrNull { !it.isTerminal }?.let(::liveChanged) }
        while (true) {
            try {
                liveClient.events().collect { liveChanged(it) }
            } catch (e: CancellationException) {
                throw e
            } catch (_: NoComputerException) {
                return
            } catch (_: Exception) {
            }
            delay(5_000)
        }
    }

    private fun advanceAfterSpeech() {
        if (!isActive) return
        if (!isPushToTalk && !isMuted) startListening() else state = TurnState.Idle
    }

    // Audio focus: iOS ducks others and pauses on a phone call / Siri interruption.
    private val focusListener = AudioManager.OnAudioFocusChangeListener { change ->
        if (!isActive) return@OnAudioFocusChangeListener
        when (change) {
            AudioManager.AUDIOFOCUS_LOSS, AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> {
                retry?.cancel()
                suppressNextDictationEnd = dictation.isRecording
                dictation.stop()
                speaker.stop()
                statusLine = "Paused — audio interrupted"
                state = TurnState.Idle
            }
            AudioManager.AUDIOFOCUS_GAIN -> if (!isPushToTalk && !isMuted && state == TurnState.Idle) startListening()
        }
    }

    private fun requestFocus() {
        if (Build.VERSION.SDK_INT >= 26) {
            val req = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK)
                .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ASSISTANT).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
                .setOnAudioFocusChangeListener(focusListener)
                .build()
            focusRequest = req
            audio.requestAudioFocus(req)
        }
    }

    private fun abandonFocus() {
        if (Build.VERSION.SDK_INT >= 26) focusRequest?.let { audio.abandonAudioFocusRequest(it) }
        focusRequest = null
    }

    companion object {
        private const val LIVE_LINES_KEPT = 12

        /** iOS sentences(in:): break after . ! ? or a newline, keeping the terminator. */
        fun sentences(text: String): List<String> {
            val out = ArrayList<String>()
            val cur = StringBuilder()
            for (ch in text) {
                cur.append(ch)
                if (ch == '.' || ch == '!' || ch == '?' || ch == '\n') {
                    cur.toString().trim().takeIf { it.isNotEmpty() }?.let { out += it }
                    cur.clear()
                }
            }
            cur.toString().trim().takeIf { it.isNotEmpty() }?.let { out += it }
            return out
        }
    }
}

/** How long to wait before listening again after each recognizer error in a row; null once it has failed enough. */
internal class ListenFailures {
    private var count = 0

    fun next(): Long? = WAITS_MS.getOrNull(count++)

    /** Something was heard, a listen ended without an error, or the person acted. */
    fun reset() { count = 0 }

    private companion object { val WAITS_MS = listOf(2_000L, 5_000L) }
}

/** iOS VoiceHost: one voice session per chat, shown full screen or as the bar over the composer. */
class VoiceHost(private val context: Context) {
    enum class Presentation { None, Bar, Full, Floating }

    var presentation by mutableStateOf(Presentation.None)
    var viewModel by mutableStateOf<VoiceModeViewModel?>(null)
        private set
    val dictation = Dictation(context)
    val speaker by lazy { Speaker(context) }
    /** Gap run GS-D: what this session listens and speaks with (VoiceEngines.choose). */
    var listener by mutableStateOf<VoiceListener>(dictation)
        private set
    private var replySpeaker: ReplySpeaker? = null
    val isActive: Boolean get() = viewModel != null
    /** True while replies are read by the on-phone Kokoro voice (the voice settings sheet then lists Kokoro's voices). */
    val repliesInKokoro: Boolean get() = replySpeaker is KokoroSpeaker

    /**
     * iOS VoiceHost.start: starts a voice conversation in [presentation] (a no-op when one is live: it only changes
     * the presentation). Like iOS, the composer starts it as the bar over the composer; the bar expands to full.
     * [bot] is the bot this chat is with: its own Kokoro voice reads the replies on the on-phone engine.
     */
    fun start(chat: ChatViewModel, runtimeModelId: String?, effort: String?, bot: VoiceBot? = null, presentation: Presentation = Presentation.Bar) {
        VoicePrefs.load(context)
        if (viewModel == null) {
            val choice = VoiceEngines.choose(context, VoicePrefs.interactionMode == VoiceInteractionMode.PushToTalk, dictation, speaker, botVoice = bot?.voiceId)
            replySpeaker?.takeIf { it !== choice.speaker && it !== speaker }?.shutdown()
            listener = choice.listener
            replySpeaker = choice.speaker
            val model = VoiceModeViewModel(context, chat, runtimeModelId, effort, choice.listener, choice.speaker, choice.label, choice.notice)
            choice.listener.onStopped = { viewModel?.dictationEnded() }
            choice.speaker.onFinished = { viewModel?.speakerFinished() }
            speaker.onFinished = { viewModel?.speakerFinished() }
            viewModel = model
            model.begin()
        }
        this.presentation = presentation
    }

    /** Ends the session; the seconds for the summary card, or null when none was running. */
    fun end(): Int? {
        val vm = viewModel ?: return null
        val seconds = vm.endSession()
        viewModel = null
        presentation = Presentation.None
        replySpeaker?.stop()
        speaker.stop()
        return seconds
    }

    fun dispose() {
        end()
        replySpeaker?.takeIf { it !== speaker }?.shutdown()
        replySpeaker = null
        speaker.shutdown()
    }
}

/**
 * Allternit Live: the call view under the composer (Eoj's pick) while a run works; nothing when none does, so the
 * bar and full-screen call behave as before. Place it right after the composer in the chat column.
 */
@Composable
fun VoiceLiveDeckSlot(host: VoiceHost, onEnd: (Int) -> Unit) {
    val vm = host.viewModel ?: return
    if (vm.liveRun != null && host.presentation != VoiceHost.Presentation.None) LiveVoiceDeck(host, vm, onEnd)
}

/** iOS VoiceHostWiring: the transcript, errors and the chat feed flow into the view model. */
@Composable
fun VoiceHostWiring(host: VoiceHost, chat: ChatViewModel) {
    LaunchedEffect(host) { snapshotFlow { host.listener.transcript }.collect { host.viewModel?.liveTranscript = it } }
    LaunchedEffect(host) { snapshotFlow { host.listener.status }.collect { host.viewModel?.packStatus(it) } }
    LaunchedEffect(host) { snapshotFlow { host.listener.errorMessage }.collect { m -> if (m != null) host.viewModel?.dictationFailed(m) } }
    LaunchedEffect(host, chat) { snapshotFlow { chat.messages }.collect { host.viewModel?.replyUpdated(it) } }
    LaunchedEffect(host) { snapshotFlow { host.viewModel }.collectLatest { it?.followLive() } }
    DisposableEffect(host) { onDispose { host.dispose() } }
}

private fun TurnState.statusLabel(vm: VoiceModeViewModel): String = when (this) {
    TurnState.Idle -> if (vm.isMuted) "Muted" else if (vm.isPushToTalk) "Hold to talk" else "Tap to talk"
    TurnState.Listening -> "Listening…"
    TurnState.Thinking -> "Thinking…"
    TurnState.Speaking -> "Speaking…"
}

/** iOS stateTint: the turn state's two colours (blue family listening, warm speaking), eased over 0.8 s like iOS. */
@Composable
private fun rememberStateTint(state: TurnState): Pair<Color, Color> {
    val c = AllternitTheme.colors
    val target = when (state) {
        TurnState.Idle -> c.bgTertiary to c.bgSecondary
        TurnState.Listening -> AllternitStatic.StatusInfo to Color(0xFF1E3A8A)
        TurnState.Thinking -> Color(0xFF7C8DB0) to Color(0xFF2E3A52)
        TurnState.Speaking -> c.accentPrimary to Color(0xFF7C3A1E)
    }
    val primary by animateColorAsState(target.first, tween(800), label = "voiceTint1")
    val secondary by animateColorAsState(target.second, tween(800), label = "voiceTint2")
    return primary to secondary
}

/**
 * iOS VoiceModeView: full-screen voice mode. Like iOS it has two stages:
 *
 * - A bot's chat ([bot] set, iOS botStage): "Talking with <bot>", the bot's avatar as the speaker's face at 148 in the
 *   bot's own live mode look (Settings › Voice › Live mode, a bot's own pick winning), the bot's colour, the state in
 *   words, the captions band and the controls.
 * - A plain chat (iOS plainStage): the Allternit thinking mark as the speaker's face at 148 in the default live mode
 *   look and colour (Settings › Voice › Live mode; Eoj 2026-11-20: the pick shows in every voice chat; "Bot's colour"
 *   keeps the spectrum here), over the soft ambient light tinted by the turn state (blue listening, warm speaking).
 *   Under it the reply in serif (else the state in words, "Listening…"), "Tap to interrupt" while a tap would act,
 *   your words in italics, the engine ("On this device") just above the controls, and the glow behind the mic.
 *
 * Controls (both stages): settings, minimize to the bar, the mic (tap mutes; hold talks in push to talk) and end. The
 * ambient glows are full-screen radial gradients, not blurred boxes: `Modifier.blur` clips to its box (hard-edged
 * rectangles on Android 12+) and does nothing below API 31.
 */
@Composable
fun VoiceModeView(host: VoiceHost, viewModel: VoiceModeViewModel, onEnd: (Int) -> Unit, bot: VoiceBot? = null, orbTravel: () -> Float = { 0f }) {
    SpeakerLookStore.load(LocalContext.current)
    var settingsOpen by remember { mutableStateOf(false) }
    val tint = rememberStateTint(viewModel.state)
    val controls: @Composable () -> Unit = {
        VoicePresentationButtons(host, viewModel)
        ControlsRow(host, viewModel, onEnd, tint.first) { settingsOpen = true }
    }
    if (bot != null) BotStage(host, viewModel, bot, controls, orbTravel) else PlainStage(host, viewModel, tint, controls, orbTravel)
    if (settingsOpen) VoiceSettingsSheet(host.speaker, bot, kokoro = host.repliesInKokoro) { settingsOpen = false }
}

/** A tap that interrupts the reply (iOS onTapGesture { viewModel.interrupt() }); no ripple, like iOS. */
@Composable
private fun interruptModifier(vm: VoiceModeViewModel): Modifier = Modifier.clickable(
    interactionSource = remember { MutableInteractionSource() }, indication = null,
    enabled = vm.canInterrupt, onClickLabel = "Interrupt",
) { vm.interrupt() }

/** iOS botStage. */
@Composable
private fun BotStage(host: VoiceHost, viewModel: VoiceModeViewModel, bot: VoiceBot, controls: @Composable () -> Unit, orbTravel: () -> Float) {
    val c = AllternitTheme.colors
    val (style, palette) = SpeakerLookStore.look(bot.id)
    val botColor = bot.color
    val state = viewModel.state
    val statusLabel = state.statusLabel(viewModel)
    val youTalking = state == TurnState.Listening && viewModel.liveTranscript.isNotEmpty()
    val captionText = when {
        youTalking -> viewModel.liveTranscript
        state == TurnState.Speaking || state == TurnState.Thinking -> viewModel.replyText
        else -> ""
    }
    val quiet = when {
        viewModel.isConnecting -> "Connecting"
        state == TurnState.Thinking && viewModel.replyText.isEmpty() -> "${bot.name} is thinking"
        else -> null
    }
    val interrupt = interruptModifier(viewModel)
    Box(Modifier.fillMaxSize().background(c.bgPrimary).testTag("voiceMode")) {
        Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding(), horizontalAlignment = Alignment.CenterHorizontally) {
            Text("Talking with ${bot.name}", color = c.textSecondary, fontSize = 15.sp, fontWeight = FontWeight.Medium, modifier = Modifier.padding(top = 12.dp).testTag("voiceTalkingWith"))
            Spacer(Modifier.weight(1f))
            VoiceSpeakerView(
                phase = state.speakerPhase(viewModel.isConnecting), muted = viewModel.isMuted, style = style, palette = palette,
                botColor = botColor, sizeDp = 148f, level = { host.listener.micLevel },
                modifier = Modifier.orbTravel(orbTravel).then(interrupt).testTag("voiceSpeaker"),
            ) { bot.face(148f) }
            Text(
                statusLabel.uppercase(), color = c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, letterSpacing = 1.6.sp,
                modifier = Modifier.padding(top = 8.dp).semantics { contentDescription = statusLabel }.testTag("voiceStatus"),
            )
            viewModel.engineLabel?.let { Text(it, color = c.textSecondary, fontSize = 11.sp, modifier = Modifier.padding(top = 6.dp).testTag("voiceEngine")) }
            viewModel.statusLine?.let {
                Text(it, color = AllternitStatic.StatusWarning, fontSize = 12.sp, textAlign = TextAlign.Center, modifier = Modifier.padding(horizontal = 32.dp).padding(top = 6.dp))
            }
            Spacer(Modifier.weight(1f))
            Box(Modifier.fillMaxWidth().padding(horizontal = 14.dp).padding(bottom = 14.dp).then(interrupt), contentAlignment = Alignment.Center) {
                VoiceCaptions(
                    you = youTalking, name = bot.name, text = captionText, quiet = quiet, sizeSp = SpeakerLookStore.captionSize.sp, color = botColor,
                    avatar = { bot.face(18f) },
                )
            }
            controls()
        }
    }
}

/**
 * iOS plainStage: the ambient light, the thinking mark in the default live mode look, the reply (or the state) in
 * serif, your words in italics, the engine, the controls.
 */
@Composable
private fun PlainStage(host: VoiceHost, vm: VoiceModeViewModel, tint: Pair<Color, Color>, controls: @Composable () -> Unit, orbTravel: () -> Float) {
    val c = AllternitTheme.colors
    val state = vm.state
    val (style, palette) = SpeakerLookStore.look(null)
    val interrupt = interruptModifier(vm)
    Box(Modifier.fillMaxSize().background(c.bgPrimary).testTag("voiceMode")) {
        AmbientLight(state, tint)
        Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding(), horizontalAlignment = Alignment.CenterHorizontally) {
            // iOS centerContent between two spacers.
            Column(Modifier.weight(1f).fillMaxWidth(), verticalArrangement = Arrangement.Center, horizontalAlignment = Alignment.CenterHorizontally) {
                // The speaker: no bot, so no bot colour ("Bot's colour" keeps the spectrum).
                VoiceSpeakerView(
                    phase = state.speakerPhase(vm.isConnecting), muted = vm.isMuted, style = style, palette = palette,
                    botColor = null, sizeDp = 148f, level = { host.listener.micLevel },
                    modifier = Modifier.orbTravel(orbTravel).then(interrupt).testTag("voiceSpeaker"),
                ) { PlainVoiceFace(state, 148f) }
                Spacer(Modifier.height(8.dp))
                if (vm.replyText.isNotEmpty()) {
                    // The reply in serif (Claude voice-mode parity), scrollable; a tap while thinking or speaking interrupts.
                    Text(
                        vm.replyText, color = c.textPrimary, fontSize = 22.sp, lineHeight = 29.sp, fontWeight = FontWeight.Medium, fontFamily = AllternitSerif,
                        textAlign = TextAlign.Center,
                        modifier = Modifier.weight(1f, fill = false).fillMaxWidth().verticalScroll(rememberScrollState()).then(interrupt)
                            .padding(horizontal = 36.dp).testTag("voiceReply"),
                    )
                } else {
                    Text(
                        state.statusLabel(vm), color = c.textSecondary, fontSize = 22.sp, lineHeight = 29.sp, fontWeight = FontWeight.Medium, fontFamily = AllternitSerif,
                        textAlign = TextAlign.Center, modifier = Modifier.then(interrupt).padding(horizontal = 40.dp).testTag("voiceStatus"),
                    )
                }
                // Barge-in affordance, only while a tap would act.
                AnimatedVisibility(vm.canInterrupt, enter = fadeIn(tween(200)), exit = fadeOut(tween(200))) { InterruptHint() }
            }
            // Live transcript (Claude parity: italics, bottom); a blank line keeps the height while it's empty.
            Text(
                vm.liveTranscript.ifEmpty { " " }, color = c.textPrimary.copy(alpha = 0.85f), fontSize = 17.sp, fontStyle = FontStyle.Italic,
                textAlign = TextAlign.Center, maxLines = 3, overflow = TextOverflow.Ellipsis,
                modifier = Modifier.fillMaxWidth().padding(horizontal = 32.dp).padding(bottom = 6.dp).testTag("voiceTranscript"),
            )
            vm.engineLabel?.let { Text(it, color = c.textSecondary, fontSize = 11.sp, modifier = Modifier.padding(bottom = 4.dp).testTag("voiceEngine")) }
            // In-place error / status line: no alerts.
            vm.statusLine?.let {
                Text(it, color = AllternitStatic.StatusWarning, fontSize = 12.sp, textAlign = TextAlign.Center, modifier = Modifier.padding(horizontal = 32.dp).padding(bottom = 6.dp))
            }
            controls()
        }
    }
}

/**
 * A plain chat's speaker face: the Allternit thinking mark (the web's brand orb), drawn at [sizeDp]. ThinkingOrb has
 * two tuned sizes, so it is laid out at Avatar (64) and scaled; the speaker centres it in the face box.
 */
@Composable
private fun PlainVoiceFace(state: TurnState, sizeDp: Float) {
    ThinkingOrb(
        modifier = Modifier.requiredSize(ThinkingOrbSize.Avatar.dimension.dp).graphicsLayer {
            val k = sizeDp / ThinkingOrbSize.Avatar.dimension
            scaleX = k; scaleY = k
        },
        state = when (state) {
            TurnState.Idle, TurnState.Listening -> ThinkingOrbState.Listening
            TurnState.Thinking -> ThinkingOrbState.Breathing
            TurnState.Speaking -> ThinkingOrbState.Composing
        },
        size = ThinkingOrbSize.Avatar, paused = state == TurnState.Idle, label = "",
    )
}

/** iOS "Tap to interrupt": a small capsule under the reply. */
@Composable
private fun InterruptHint() {
    val c = AllternitTheme.colors
    Row(
        Modifier.padding(top = 10.dp, bottom = 10.dp).clip(CircleShape).background(c.fillNeutral).padding(horizontal = 12.dp, vertical = 6.dp).testTag("voiceInterruptHint"),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        Icon(painterResource(DesignR.drawable.ph_hand_tap), null, tint = c.textSecondary, modifier = Modifier.size(11.dp))
        Text("Tap to interrupt", color = c.textSecondary, fontSize = 12.sp)
    }
}

/** iOS controlsRow: settings, minimize to the bar, the mic in the middle, end. */
@Composable
private fun ControlsRow(host: VoiceHost, vm: VoiceModeViewModel, onEnd: (Int) -> Unit, glow: Color, onSettings: () -> Unit) {
    Row(Modifier.fillMaxWidth().padding(horizontal = 36.dp).padding(bottom = 20.dp), verticalAlignment = Alignment.CenterVertically) {
        RoundControl(DesignR.drawable.ph_gear, "Voice settings", "voiceSettings", onClick = onSettings)
        Spacer(Modifier.size(12.dp))
        RoundControl(DesignR.drawable.ph_arrows_in, "Minimize to voice bar", "voiceMinimize") { host.presentation = VoiceHost.Presentation.Bar }
        Spacer(Modifier.weight(1f))
        MicButton(vm, glow)
        Spacer(Modifier.weight(1f))
        Spacer(Modifier.size(56.dp))
        RoundControl(DesignR.drawable.ph_x, "End voice chat", "voiceEnd") { host.end()?.let(onEnd) }
    }
}

/**
 * iOS ambientBackground: two soft glows tinted by the turn state, breathing while listening or speaking (held still
 * with reduce motion). Painted as radial gradients over the whole screen (same look on every API level), centred
 * where iOS centres its circles.
 */
@Composable
private fun AmbientLight(state: TurnState, tint: Pair<Color, Color>) {
    val (primary, secondary) = tint
    val animating = state == TurnState.Listening || state == TurnState.Speaking
    val reduce = rememberReduceMotion()
    val pulse by rememberInfiniteTransition(label = "voicePulse").animateFloat(0f, 1f, infiniteRepeatable(tween(2200), RepeatMode.Reverse), label = "pulse")
    Box(
        Modifier.fillMaxSize().drawBehind {
            val p = if (reduce) 0.5f else pulse
            val a1 = if (animating) 0.3f + 0.2f * p else 0.25f
            val a2 = if (animating) 0.25f + 0.2f * p else 0.2f
            // iOS: a 420 pt circle blurred 120 at (-60, -180) from the centre, and a 460 pt one blurred 130 at (70, 220).
            glow(primary, a1, Offset(center.x - 60.dp.toPx(), center.y - 180.dp.toPx()), (210 + 120).dp.toPx())
            glow(secondary, a2, Offset(center.x + 70.dp.toPx(), center.y + 220.dp.toPx()), (230 + 130).dp.toPx())
        },
    )
}

/** A blurred disc's light: full strength in the middle, easing to nothing at [radius]. */
private fun DrawScope.glow(color: Color, alpha: Float, at: Offset, radius: Float) {
    val a = color.alpha * alpha
    drawRect(
        Brush.radialGradient(
            0f to color.copy(alpha = a), 0.35f to color.copy(alpha = a * 0.82f), 0.65f to color.copy(alpha = a * 0.35f), 1f to color.copy(alpha = 0f),
            center = at, radius = radius,
        ),
    )
}

/**
 * iOS micButton: a white disc (grey when muted) with the turn state's glow behind it, stronger while listening (iOS
 * `.shadow(color: tint.opacity(listening ? 0.6 : 0.2), radius: listening ? 16 : 6)`), painted as a radial gradient.
 * Hands free: a tap toggles mute. Push to talk: hold to record, release to send; a short tap still toggles mute.
 */
@Composable
private fun MicButton(vm: VoiceModeViewModel, glow: Color) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    val listening = vm.state == TurnState.Listening
    Box(
        Modifier.size(72.dp)
            .drawBehind {
                val r = size.minDimension / 2f
                val outer = r + (if (listening) 16.dp else 6.dp).toPx() * 2f
                val a = glow.alpha * (if (listening) 0.6f else 0.2f)
                val k = r / outer
                drawCircle(
                    Brush.radialGradient(
                        0f to glow.copy(alpha = a), k to glow.copy(alpha = a * 0.6f), (k + 1f) / 2f to glow.copy(alpha = a * 0.18f), 1f to glow.copy(alpha = 0f),
                        center = center, radius = outer,
                    ),
                    radius = outer,
                )
            }
            .clip(CircleShape).background(if (vm.isMuted) c.bgSecondary else Color.White)
            .testTag("voiceMic")
            .semantics { contentDescription = if (vm.isMuted) "Unmute microphone" else "Mute microphone" }
            .pointerInput(vm) {
                awaitEachGesture {
                    awaitFirstDown()
                    val downAt = System.currentTimeMillis()
                    if (vm.isPushToTalk) vm.pressBegan()
                    waitForUpOrCancellation()
                    val wasTap = System.currentTimeMillis() - downAt < 250
                    Haptics.perform(view, Haptics.Kind.Tap)
                    if (vm.isPushToTalk && !wasTap) vm.pressEnded() else vm.toggleMute()
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        Icon(painterResource(if (vm.isMuted) DesignR.drawable.ph_microphone_slash else DesignR.drawable.ph_microphone_fill), null,
            tint = if (vm.isMuted) c.textSecondary else Color.Black, modifier = Modifier.size(26.dp))
    }
}

@Composable
internal fun RoundControl(icon: Int, label: String, tag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    Box(
        Modifier.size(44.dp).clip(CircleShape).background(c.fillNeutral).border(1.dp, Color.White.copy(alpha = 0.18f), CircleShape)
            .testTag(tag)
            .clickable(role = Role.Button, onClickLabel = label) { Haptics.perform(view, Haptics.Kind.Tap); onClick() }
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) { Icon(painterResource(icon), null, tint = c.textPrimary, modifier = Modifier.size(18.dp)) }
}

/**
 * iOS ChatView's quick voice bar slot: the bar above the composer while a voice conversation runs in the bar
 * presentation. It moves in from the bottom with a fade (iOS `.move(edge: .bottom)` + `.opacity`, ease-out 0.2 s);
 * with reduce motion it appears in place.
 */
@Composable
fun VoiceBarSlot(host: VoiceHost, onEnd: (Int) -> Unit, bot: VoiceBot? = null) {
    val vm = host.viewModel
    // The last session stays on screen while the bar animates out after the session ends.
    val last = remember { arrayOfNulls<VoiceModeViewModel>(1) }
    if (vm != null) last[0] = vm
    val reduce = rememberReduceMotion()
    AnimatedVisibility(
        // While a live run works the call view is the deck under the composer (VoiceLiveDeckSlot), not this bar.
        visible = host.presentation == VoiceHost.Presentation.Bar && vm != null && vm.liveRun == null,
        enter = if (reduce) EnterTransition.None else expandVertically(tween(200, easing = LinearOutSlowInEasing), expandFrom = Alignment.Top) +
            slideInVertically(tween(200, easing = LinearOutSlowInEasing)) { it / 2 } + fadeIn(tween(200)),
        exit = if (reduce) ExitTransition.None else shrinkVertically(tween(200, easing = LinearOutSlowInEasing), shrinkTowards = Alignment.Top) +
            slideOutVertically(tween(200, easing = LinearOutSlowInEasing)) { it / 2 } + fadeOut(tween(200)),
    ) {
        last[0]?.let {
            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                VoicePresentationButtons(host, it)
                VoiceQuickBar(host, it, onEnd, bot)
            }
        }
    }
}

@Composable
private fun VoicePresentationButtons(host: VoiceHost, vm: VoiceModeViewModel) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        VoiceGuideButton(vm)
        androidx.compose.material3.TextButton(onClick = { host.presentation = VoiceHost.Presentation.Floating }) {
            Text("Float", color = AllternitTheme.colors.textPrimary)
        }
    }
}

@Composable
private fun VoiceFloatingControls(host: VoiceHost, vm: VoiceModeViewModel, onEnd: (Int) -> Unit) {
    val c = AllternitTheme.colors
    var menu by remember(vm) { mutableStateOf(false) }
    BackHandler {
        if (menu) menu = false else host.presentation = VoiceHost.Presentation.Bar
    }
    Box(Modifier.fillMaxWidth().statusBarsPadding().padding(top = 6.dp), contentAlignment = Alignment.TopCenter) {
        Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(5.dp)) {
            Row(Modifier.clip(CircleShape).background(c.bgPrimary).border(1.dp, c.borderSubtle, CircleShape)
                .padding(horizontal = 6.dp, vertical = 4.dp).testTag("floatingVoice"),
                verticalAlignment = Alignment.CenterVertically) {
                if (!rememberReduceMotion()) {
                    VoiceSpeakerRing(vm.state, vm.isMuted, host.listener.micLevel, 22, vm.isConnecting)
                }
                androidx.compose.material3.TextButton(onClick = { host.presentation = VoiceHost.Presentation.Full }, modifier = Modifier.weight(1f, fill = false)) {
                    Text(if (vm.isConnecting) "Connecting" else if (vm.state == TurnState.Idle && !vm.isMuted) "Paused"
                        else vm.state.statusLabel(vm), color = c.textPrimary, maxLines = 1)
                }
                BarButton(if (vm.isMuted) DesignR.drawable.ph_microphone_slash else DesignR.drawable.ph_microphone_fill,
                    if (vm.isMuted) "Unmute" else "Mute to type in chat", "floatMute") { vm.toggleMute() }
                androidx.compose.material3.TextButton(onClick = { menu = !menu }) { Text("More", color = c.textPrimary) }
                if (vm.canInterrupt) {
                    androidx.compose.material3.TextButton(onClick = { vm.interrupt() }, modifier = Modifier.semantics {
                        contentDescription = "Stop reply"
                    }) { Text("Stop", color = c.textPrimary) }
                }
            }
            if (menu) {
                Column(Modifier.clip(RoundedCornerShape(20.dp)).background(c.bgPrimary).padding(8.dp),
                    horizontalAlignment = Alignment.CenterHorizontally) {
                    VoiceGuideButton(vm)
                    androidx.compose.material3.TextButton(onClick = { host.presentation = VoiceHost.Presentation.Bar }) {
                        Text("Dock in chat", color = c.textPrimary)
                    }
                    androidx.compose.material3.TextButton(onClick = { host.end()?.let(onEnd) }) {
                        Text("End voice", color = AllternitStatic.StatusError)
                    }
                }
            } else if (vm.guideNext) {
                Box(Modifier.clip(CircleShape).background(c.bgPrimary)) { VoiceGuideButton(vm) }
            } else {
                vm.statusLine?.let { Text(it, color = c.textPrimary, fontSize = 12.sp,
                    modifier = Modifier.clip(RoundedCornerShape(12.dp)).background(c.bgPrimary).padding(8.dp)) }
            }
        }
    }
}

@Composable
private fun VoiceGuideButton(vm: VoiceModeViewModel) {
    val c = AllternitTheme.colors
    androidx.compose.material3.TextButton(
        onClick = { vm.guideNext = !vm.guideNext },
        enabled = !vm.isMuted && !vm.isConnecting,
        modifier = Modifier.testTag("voiceGuide"),
    ) {
        Text(if (vm.guideNext) "Guiding next question · Cancel" else "Guide next question",
            color = if (vm.isMuted) c.textSecondary else c.textPrimary,
            fontSize = 14.sp, fontWeight = if (vm.guideNext) FontWeight.Bold else FontWeight.Medium)
    }
}

/** Where the bar's orb sits on screen (root coordinates): the full view's orb travels to and from here. */
internal object VoiceOrbAnchor {
    var bar: Rect? = null
    /** True while the full view (and its flying orb) is on screen or flying; the bar's own orb stays invisible then. */
    var fullShown by mutableStateOf(false)
}

/** Reports this box as the bar's orb position. */
internal fun Modifier.orbAnchor(): Modifier = onGloballyPositioned { VoiceOrbAnchor.bar = it.boundsInRoot() }

/**
 * Shared-bounds move for the voice orb (4.6): [travel] 0 = in place, 1 = at the bar's orb. The orb is moved and
 * scaled as one layer, so its level breathing keeps running inside. With no bar position yet (voice opened straight
 * to full) or on first appearance, a dot grows into the orb on a spring. Reduce motion: no move, no grow.
 */
@Composable
internal fun Modifier.orbTravel(travel: () -> Float): Modifier {
    val reduce = rememberReduceMotion()
    var self by remember { mutableStateOf<Rect?>(null) }
    val grow = remember { Animatable(if (reduce) 1f else 0.15f) }
    LaunchedEffect(reduce) { if (reduce) grow.snapTo(1f) else grow.animateTo(1f, spring(dampingRatio = 0.6f, stiffness = 380f)) }
    return this.onGloballyPositioned { self = it.boundsInRoot() }.graphicsLayer {
        if (reduce) return@graphicsLayer
        val t = travel()
        val bar = VoiceOrbAnchor.bar
        val me = self
        if (t > 0f && bar != null && me != null && me.width > 0f) {
            translationX = (bar.center.x - me.center.x) * t
            translationY = (bar.center.y - me.center.y) * t
            val k = androidx.compose.ui.util.lerp(1f, bar.width / me.width, t)
            scaleX = k; scaleY = k
        } else {
            scaleX = grow.value; scaleY = grow.value
        }
    }
}

/**
 * iOS ChatView's fullScreenCover for voice mode: it slides up over the whole chat (a fade with reduce motion), and
 * Back returns to the bar, as iOS's dismiss does.
 */
@Composable
fun VoiceFullSlot(host: VoiceHost, onEnd: (Int) -> Unit, bot: VoiceBot? = null) {
    val vm = host.viewModel
    val last = remember { arrayOfNulls<VoiceModeViewModel>(1) }
    if (vm != null) last[0] = vm
    if (host.presentation == VoiceHost.Presentation.Floating && vm != null) {
        VoiceFloatingControls(host, vm, onEnd)
    }
    // A live run keeps the thread visible: the deck under the composer replaces the full-screen call.
    val visible = host.presentation == VoiceHost.Presentation.Full && vm != null && vm.liveRun == null
    BackHandler(enabled = visible) { host.presentation = if (host.isActive) VoiceHost.Presentation.Bar else VoiceHost.Presentation.None }
    val reduce = rememberReduceMotion()
    AnimatedVisibility(
        visible = visible,
        // The orb travels between the bar and here (4.6), so the screen fades around it instead of sliding.
        // Reduce motion (system or app): a plain crossfade, no travel.
        // The fade-out starts late so the flying orb stays solid until it lands on the bar's orb.
        enter = fadeIn(tween(if (reduce) 150 else 220)),
        exit = if (reduce) fadeOut(tween(150)) else fadeOut(tween(120, delayMillis = 140)),
    ) {
        // Hide the bar's own orb for the whole flight; it shows again in one frame when this content is removed.
        if (!reduce) DisposableEffect(Unit) {
            VoiceOrbAnchor.fullShown = true
            onDispose { VoiceOrbAnchor.fullShown = false }
        }
        val travel by transition.animateFloat(
            transitionSpec = { spring(dampingRatio = 0.82f, stiffness = 320f) }, label = "voiceOrbTravel",
        ) { if (it == EnterExitState.Visible) 0f else 1f }
        last[0]?.let { VoiceModeView(host, it, onEnd, bot, orbTravel = { if (reduce) 0f else travel }) }
    }
}

/**
 * The Meetings screens' small status ring (voice mode and its quick bar draw [VoiceSpeakerView] in the live mode
 * look instead): it breathes with a level while listening, with a syllable rhythm while speaking, and turns slowly
 * while thinking or connecting. Muted draws it grey and still.
 */
@Composable
fun VoiceSpeakerRing(state: TurnState, muted: Boolean, level: Float, size: Int, connecting: Boolean = false) {
    val c = AllternitTheme.colors
    val t by rememberInfiniteTransition(label = "ring").animateFloat(0f, 1000f, infiniteRepeatable(tween(1_000_000)), label = "t")
    val time = t
    val lv = when {
        muted -> 0f
        state == TurnState.Listening -> level
        state == TurnState.Speaking -> (kotlin.math.sin(time * 11) * 0.5f + kotlin.math.sin(time * 3.1f) * 0.35f + 0.25f).coerceIn(0f, 1f) * 0.8f
        else -> 0f
    }
    val color = when {
        muted -> c.textTertiary
        state == TurnState.Speaking -> c.accentPrimary
        state == TurnState.Listening -> Color(0xFF3B82F6)
        else -> Color(0xFF7C8DB0)
    }
    Canvas(Modifier.size((size * 1.4f).dp).semantics { contentDescription = "" }) {
        val r = this.size.minDimension * 0.34f
        drawCircle(color.copy(alpha = 0.18f + lv * 0.25f), radius = r * (1.15f + lv * 0.25f))
        val working = state == TurnState.Thinking || connecting
        val n = 48
        for (i in 0 until n) {
            val ang = (i.toFloat() / n) * (2 * Math.PI).toFloat() + if (working) time * 0.8f else 0f
            val wob = 0.5f + 0.5f * kotlin.math.sin(time * 6 + i * 1.7f)
            val amp = if (working) 0.3f + 0.7f * ((kotlin.math.sin(time * 4 - i * 0.5f) + 1) / 2) else 0.2f + lv * 1.4f * wob
            val inner = r * 0.98f
            val outer = r * (1.02f + amp * 0.16f)
            val cx = center.x; val cy = center.y
            drawLine(color.copy(alpha = 0.35f + minOf(0.65f, amp)), Offset(cx + kotlin.math.cos(ang) * inner, cy + kotlin.math.sin(ang) * inner),
                Offset(cx + kotlin.math.cos(ang) * outer, cy + kotlin.math.sin(ang) * outer), strokeWidth = 3.dp.toPx())
        }
        drawCircle(color.copy(alpha = 0.6f), radius = r * 0.92f, style = Stroke(1.5.dp.toPx()))
    }
}

/**
 * iOS VoiceQuickBar: the minimized session above the composer. A bot's chat shows the bot's face in a small version
 * of its live mode look; a plain chat shows the Allternit thinking mark in a small version of the default look. Then
 * the status (your words while you talk), the engine or the warning, and mute, expand and end.
 */
@Composable
fun VoiceQuickBar(host: VoiceHost, viewModel: VoiceModeViewModel, onEnd: (Int) -> Unit, bot: VoiceBot? = null) {
    val c = AllternitTheme.colors
    SpeakerLookStore.load(LocalContext.current)
    val state = viewModel.state
    val status = when (state) {
        TurnState.Idle -> if (viewModel.isMuted) "Muted" else "Voice paused"
        TurnState.Listening -> viewModel.liveTranscript.ifEmpty { "Listening…" }
        TurnState.Thinking -> "Thinking…"
        TurnState.Speaking -> "Speaking…"
    }
    val secondary = viewModel.statusLine ?: viewModel.engineLabel
    val shape = RoundedCornerShape(AllternitRadii.MD)
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 12.dp).padding(bottom = 6.dp).clip(shape)
            // iOS BgSecondary with Theme.borderWarmDefault (TextPrimary at 11%).
            .background(c.bgSecondary).border(1.dp, c.textPrimary.copy(alpha = 0.11f), shape)
            .padding(horizontal = 14.dp, vertical = 8.dp).testTag("voiceQuickBar"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(Modifier.size(34.dp).orbAnchor().graphicsLayer { alpha = if (VoiceOrbAnchor.fullShown) 0f else 1f }.orbTravel { 0f }, contentAlignment = Alignment.Center) {
            if (bot != null) {
                val (style, palette) = SpeakerLookStore.look(bot.id)
                VoiceSpeakerView(
                    phase = state.speakerPhase(viewModel.isConnecting), muted = viewModel.isMuted, style = style, palette = palette,
                    botColor = bot.color, sizeDp = 28f, compact = true, level = { host.listener.micLevel },
                ) { bot.face(28f) }
            } else {
                val (style, palette) = SpeakerLookStore.look(null)
                VoiceSpeakerView(
                    phase = state.speakerPhase(viewModel.isConnecting), muted = viewModel.isMuted, style = style, palette = palette,
                    botColor = null, sizeDp = 28f, compact = true, level = { host.listener.micLevel },
                ) { PlainVoiceFace(state, 28f) }
            }
        }
        Column(Modifier.weight(1f).semantics(mergeDescendants = true) { contentDescription = "Voice chat, $status" }, verticalArrangement = Arrangement.spacedBy(1.dp)) {
            Text(status, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
            secondary?.let {
                Text(it, color = if (viewModel.statusLine != null) AllternitStatic.StatusWarning else c.textSecondary, fontSize = 12.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
        }
        BarButton(
            if (viewModel.isMuted) DesignR.drawable.ph_microphone_slash else DesignR.drawable.ph_microphone_fill,
            if (viewModel.isMuted) "Unmute microphone" else "Mute microphone", "voiceBarMute",
            tint = if (viewModel.isMuted) AllternitStatic.StatusError else null,
        ) { viewModel.toggleMute() }
        BarButton(DesignR.drawable.ph_arrows_out, "Open full-screen voice", "voiceBarExpand") { host.presentation = VoiceHost.Presentation.Full }
        BarButton(DesignR.drawable.ph_x, "End voice chat", "voiceBarEnd") { host.end()?.let(onEnd) }
    }
}

/** iOS barButton: a 36 pt glass circle with a 14 pt glyph. */
@Composable
internal fun BarButton(icon: Int, label: String, tag: String, tint: Color? = null, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    val view = LocalView.current
    Box(
        Modifier.size(36.dp).clip(CircleShape).background(c.fillNeutral).testTag(tag)
            .clickable(role = Role.Button, onClickLabel = label) { Haptics.perform(view, Haptics.Kind.Tap); onClick() }
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) { Icon(painterResource(icon), null, tint = tint ?: c.textPrimary, modifier = Modifier.size(15.dp)) }
}

/** iOS VoiceSummaryCardView: "Voice chat ended · 2m 5s" with thumbs up / down (local, like iOS). */
@Composable
fun VoiceSummaryCard(summary: VoiceSummary) {
    val c = AllternitTheme.colors
    var feedback by remember { mutableStateOf(0) }
    Row(
        Modifier.widthIn(max = 360.dp).fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.bgPrimary)
            .border(1.dp, c.borderSubtle, RoundedCornerShape(12.dp)).padding(12.dp).testTag("voiceSummaryCard"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(Modifier.size(36.dp).clip(CircleShape).background(c.accentPrimary.copy(alpha = 0.14f)), contentAlignment = Alignment.Center) {
            Icon(painterResource(com.allternit.core.design.R.drawable.ph_waveform), null, tint = c.accentPrimary, modifier = Modifier.size(16.dp))
        }
        Column(Modifier.weight(1f)) {
            Text("Voice chat ended · ${summary.formattedDuration}", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
            Text("The conversation continues below", color = c.textSecondary, fontSize = 11.sp)
        }
        Icon(painterResource(com.allternit.core.design.R.drawable.ph_thumbs_up), "Good session", tint = if (feedback == 1) c.textPrimary else c.textTertiary,
            modifier = Modifier.size(30.dp).clip(CircleShape).clickable { feedback = if (feedback == 1) 0 else 1 }.padding(7.dp))
        Icon(painterResource(com.allternit.core.design.R.drawable.ph_thumbs_down), "Bad session", tint = if (feedback == -1) c.textPrimary else c.textTertiary,
            modifier = Modifier.size(30.dp).clip(CircleShape).clickable { feedback = if (feedback == -1) 0 else -1 }.padding(7.dp))
    }
}

/**
 * iOS VoiceCaptionsView: TV-style captions in a dark band. The speaker's chip in their colour (or "You" with a live
 * dot), the reply's words appearing at a speaking pace (all at once for you, or with reduce motion), and past two
 * lines the text rolls up, the older line fading out at the top. Between turns a quiet "is thinking" line keeps the
 * band from going blank. [sizeSp] is Settings › Voice › Live mode › Caption size (15, 17 or 21).
 */
@Composable
fun VoiceCaptions(
    you: Boolean,
    name: String,
    text: String,
    quiet: String? = null,
    sizeSp: Float = 17f,
    color: Color? = null,
    avatar: (@Composable () -> Unit)? = null,
) {
    val reduce = rememberReduceMotion()
    val words = remember(text) { text.split(Regex("\\s+")).filter { it.isNotEmpty() } }
    var shown by remember { mutableStateOf(0) }
    var lastText by remember { mutableStateOf("") }
    LaunchedEffect(text) {
        if (!text.startsWith(lastText)) shown = 0
        lastText = text
    }
    LaunchedEffect(text, shown) {
        if (!you && !reduce && shown < words.size) { delay(170); shown += 1 }
    }
    if (text.isEmpty() && quiet == null) return
    val visible = words.take(if (you || reduce) words.size else minOf(shown, words.size)).joinToString(" ")
    val chip = color ?: AllternitTheme.colors.accentPrimary
    val lineHeight = sizeSp * 1.38f
    // Rough check for more than two lines, for the top fade only (iOS wordsOverflow).
    val overflow = visible.length > maxOf(18, (300 / (sizeSp * 0.55f)).toInt()) * 2
    val band = RoundedCornerShape(16.dp)
    Column(
        Modifier.widthIn(max = 640.dp).fillMaxWidth().clip(band)
            .background(Brush.verticalGradient(listOf(Color(0xCC1C1C1F), Color(0xE0121214))))
            .border(1.dp, Color.White.copy(alpha = 0.08f), band)
            .padding(start = 14.dp, end = 14.dp, top = 10.dp, bottom = 12.dp).testTag("voiceCaptions")
            .clearAndSetSemantics { contentDescription = if (text.isEmpty()) quiet.orEmpty() else "${if (you) "You" else name}: $text" },
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(
            Modifier.height(22.dp).clip(CircleShape).background(if (you) Color.White.copy(alpha = 0.12f) else chip.copy(alpha = chip.alpha * 0.22f))
                .padding(start = if (you || avatar == null) 8.dp else 3.dp, end = 8.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            if (you) Box(Modifier.size(6.dp).clip(CircleShape).background(Color(0xFFFF5A4E)))
            else if (avatar != null) Box(Modifier.size(18.dp).clip(CircleShape).background(Color.White.copy(alpha = 0.92f)), contentAlignment = Alignment.Center) { avatar() }
            Text(
                (if (you) "You" else name).uppercase(),
                color = if (you) Color.White.copy(alpha = 0.85f) else lerp(chip.copy(alpha = 1f), Color.White, 0.45f),
                fontSize = 11.sp, fontWeight = FontWeight.SemiBold, letterSpacing = 0.9.sp, maxLines = 1,
            )
        }
        // Newest lines at the bottom; older ones roll off the top.
        Box(
            Modifier.fillMaxWidth().height((lineHeight * 2).dp).clipToBounds()
                .graphicsLayer { compositingStrategy = CompositingStrategy.Offscreen }
                .drawWithContent {
                    drawContent()
                    if (overflow) drawRect(Brush.verticalGradient(0f to Color.Transparent, 0.34f to Color.Black), blendMode = BlendMode.DstIn)
                },
            contentAlignment = Alignment.BottomStart,
        ) {
            if (text.isEmpty() && quiet != null) {
                Text("$quiet …", color = Color.White.copy(alpha = 0.55f), fontStyle = FontStyle.Italic, fontWeight = FontWeight.Medium, fontSize = (sizeSp * 0.88f).sp)
            } else {
                Text(
                    visible, color = if (you) Color.White.copy(alpha = 0.78f) else Color.White, fontSize = sizeSp.sp, lineHeight = lineHeight.sp,
                    fontWeight = FontWeight.Medium, modifier = Modifier.fillMaxWidth().wrapContentHeight(align = Alignment.Bottom, unbounded = true),
                )
            }
        }
    }
}

/** A stable id for test fixtures and keys. */
internal fun newVoiceId(): String = UUID.randomUUID().toString()

// ── Allternit Live (live_run.v1, CONTRACT.md) ───────────────────────────────────────────────────
// A view over streams the computer already has: this app reads the run, sends `steer`, `stop`, `answer` and
// `result_action` commands, and never approves anything itself (the run resolves each ask through its own store).

/** One agent acting in a run (`actors[]`). [color] is `#rrggbb`; [display] is `here` or `own`. */
data class LiveActor(val id: String, val name: String, val color: String?, val display: String, val task: String?, val status: String)

/** An open ask (`needsYou[]`): "Mail needs you". [actions] is a subset of approve, edit, not_yet. */
data class LiveNeedsYou(
    val id: String, val actorId: String?, val kind: String, val appName: String?, val title: String,
    val detail: String?, val actions: Set<String>, val pauseUntil: String?,
)

/** A result card (`results[]`): status is held, done, waiting, sent or failed. */
data class LiveResult(
    val id: String, val actorId: String?, val appName: String?, val status: String, val title: String,
    val value: String?, val detail: String?, val rows: List<Pair<String, String>>, val actions: Set<String>,
)

/** One line of the thread the call view shows: yours (italic bubble) or a tool line ("+ On it."). */
data class LiveLine(val you: Boolean, val text: String)

/** The `LiveRun` envelope reduced to what the phone draws. */
data class LiveRunView(
    val runId: String, val threadId: String?, val computerId: String?, val state: String,
    val voicePhase: String, val voiceSpeaker: String?, val partial: String?,
    val lastWho: String?, val lastText: String?,
    val actors: List<LiveActor>, val displayMode: String, val ownLabel: String?, val previewAvailable: Boolean,
    val needsYou: List<LiveNeedsYou>, val results: List<LiveResult>, val summary: String?, val errorMessage: String?,
) {
    val isTerminal: Boolean get() = state == "done" || state == "stopped" || state == "error"
    val activeActors: List<LiveActor> get() = actors.filter { it.status == "working" || it.status == "waiting" }
    /** The phone's island words, in liveIslandView's order: terminal, needs you, you talking, away, N working. */
    val islandLabel: String
        get() = when {
            state == "done" -> "Done"
            state == "stopped" -> "Stopped"
            state == "error" -> "Something went wrong"
            needsYou.isNotEmpty() -> needsYou.first().appName?.let { "$it needs you" } ?: "Needs you"
            voicePhase == "listening" && voiceSpeaker == "you" -> "Listening"
            state == "away" -> "On their own computer"
            activeActors.size == 1 -> "${activeActors.first().name} working"
            activeActors.size > 1 -> "${activeActors.size} working"
            else -> "Working"
        }
    /** Tool lines for this envelope: each actor's chip text, then the agent's last spoken line. */
    fun toolTexts(): List<String> =
        actors.mapNotNull { a -> a.task?.takeIf { it.isNotBlank() }?.let { "${a.name}: $it" } } +
            listOfNotNull(lastText?.takeIf { lastWho == "agent" && it.isNotBlank() })
}

object LiveRunJson {
    private fun JsonElement?.lo(): JsonObject? = this as? JsonObject
    private fun JsonObject?.ls(k: String): String? = (this?.get(k) as? JsonPrimitive)?.takeIf { it !is JsonNull }?.content
    private fun JsonObject?.la(k: String): List<JsonElement> = (this?.get(k) as? JsonArray).orEmpty()

    fun parse(o: JsonObject?): LiveRunView? {
        o ?: return null
        val runId = o.ls("runId") ?: return null
        val voice = o["voice"].lo()
        val last = voice?.get("lastLine").lo()
        val display = o["display"].lo()
        return LiveRunView(
            runId = runId, threadId = o.ls("threadId"), computerId = o.ls("computerId"), state = o.ls("state") ?: "working",
            voicePhase = voice.ls("phase") ?: "idle", voiceSpeaker = voice.ls("speaker"), partial = voice.ls("partial"),
            lastWho = last.ls("who"), lastText = last.ls("text"),
            actors = o.la("actors").mapNotNull { e ->
                val a = e.lo() ?: return@mapNotNull null
                LiveActor(a.ls("actorId") ?: return@mapNotNull null, a.ls("name").orEmpty(), a.ls("color"), a.ls("display") ?: "here", a.ls("task"), a.ls("status") ?: "working")
            },
            displayMode = display.ls("mode") ?: "here", ownLabel = display?.get("ownTarget").lo().ls("label"),
            previewAvailable = (display?.get("previewAvailable") as? JsonPrimitive)?.booleanOrNull == true,
            needsYou = o.la("needsYou").mapNotNull { e ->
                val n = e.lo() ?: return@mapNotNull null
                LiveNeedsYou(
                    n.ls("id") ?: return@mapNotNull null, n.ls("actorId"), n.ls("kind") ?: "other", n["app"].lo().ls("name"),
                    n.ls("title").orEmpty(), n.ls("detail"), n.la("actions").mapNotNull { (it as? JsonPrimitive)?.content }.toSet(), n.ls("pauseUntil"),
                )
            },
            results = o.la("results").mapNotNull { e ->
                val r = e.lo() ?: return@mapNotNull null
                LiveResult(
                    r.ls("id") ?: return@mapNotNull null, r.ls("actorId"), r["app"].lo().ls("name"), r.ls("status") ?: "done", r.ls("title").orEmpty(),
                    r.ls("value"), r.ls("detail"),
                    r.la("rows").mapNotNull { x -> val row = x.lo(); (row.ls("label") ?: return@mapNotNull null) to row.ls("value").orEmpty() },
                    r.la("actions").mapNotNull { (it as? JsonPrimitive)?.content }.toSet(),
                )
            },
            summary = o.ls("summary"), errorMessage = o["error"].lo().ls("message"),
        )
    }

    /** One `live.run.changed` frame from the events feed, or null for any other event. */
    fun parseEvent(data: String): LiveRunView? {
        val o = runCatching { kotlinx.serialization.json.Json.parseToJsonElement(data) }.getOrNull().lo() ?: return null
        if (o.ls("type") != "live.run.changed") return null
        return parse(o["run"].lo())
    }
}

/**
 * Talks to the computer's Live routes through the relay: `GET /api/v1/live/runs?active=1`, `POST .../{runId}/commands`
 * and the `live.run.changed` events. Every call returns null or false on failure, never throws (the caller shows a
 * quiet retry line); [NoComputerException] from [events] means there is no computer, an empty state.
 */
class LiveRunClient(private val backend: ChatBackend, private val targetRuntimeId: String? = null) {
    suspend fun active(): List<LiveRunView> {
        val r = backend.runtimeJson("GET", "/api/v1/live/runs?active=1", null, targetRuntimeId) as? RuntimeCall.Ok ?: return emptyList()
        return ((r.body as? JsonObject)?.get("runs") as? JsonArray).orEmpty().mapNotNull { LiveRunJson.parse(it as? JsonObject) }
    }

    private suspend fun command(runId: String, body: JsonObject, yes: Boolean = false): LiveRunView? {
        val r = backend.runtimeJson("POST", "/api/v1/live/runs/" + android.net.Uri.encode(runId) + "/commands", body.toString(), targetRuntimeId,
            headers = if (yes) com.allternit.feature.chat.personProof() else emptyMap())
        return (r as? RuntimeCall.Ok)?.let { LiveRunJson.parse(it.body as? JsonObject) }
    }

    /** A final voice turn (or typed text) during a run steers it; it never starts a new run. */
    suspend fun steer(runId: String, text: String): Boolean =
        command(runId, buildJsonObject { put("command", "steer"); put("runId", runId); put("text", text) }) != null

    /** No [actorId] stops every actor. */
    suspend fun stop(runId: String, actorId: String? = null): Boolean =
        command(runId, buildJsonObject { put("command", "stop"); put("runId", runId); if (actorId != null) put("actorId", actorId) }) != null

    /** [action] is approve, edit or not_yet. The run resolves the ask through its own approval store. */
    suspend fun answer(runId: String, needsYouId: String, action: String, text: String? = null): Boolean =
        command(runId, buildJsonObject {
            put("command", "answer"); put("runId", runId); put("needsYouId", needsYouId); put("action", action)
            if (text != null) put("text", text)
        }, yes = action == "approve") != null

    /** [action] is send, edit or open. `send` on a waiting card still goes through its approval. */
    suspend fun resultAction(runId: String, resultId: String, action: String): Boolean =
        command(runId, buildJsonObject { put("command", "result_action"); put("runId", runId); put("resultId", resultId); put("action", action) }, yes = action == "send") != null

    fun events(): Flow<LiveRunView> = flow {
        backend.runtimeEvents("/api/v1/events/stream", targetRuntimeId).collect { e -> LiveRunJson.parseEvent(e.data)?.let { emit(it) } }
    }
}
