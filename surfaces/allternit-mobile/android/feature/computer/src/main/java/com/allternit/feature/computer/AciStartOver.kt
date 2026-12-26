package com.allternit.feature.computer

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.HoldButton
import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.bool
import com.allternit.feature.artifacts.str
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonObject

// Start over: erase a cloud computer and get a fresh one (platform #4025; the web twin is ai #1863, StartOverCard.tsx).
// It lives at the end of the computer's Settings. The server decides everything: whether an erase may run, the plain
// reason when not, and the name to type. After a lost or unclear answer the card reads the state again. It never sends
// an erase again by itself.

/** `GET /api/v1/computers/:id/rebuild`: may this computer be erased now. [reason] is the server's own sentence; show it as it is. */
internal data class EraseCheck(
    val allowed: Boolean,
    /** no_recent_backup, busy, erase_running, not_supported or backup_check_failed; null when allowed. */
    val code: String?,
    val reason: String?,
    /** Null when there is none, or it was not read. */
    val lastBackupAt: String?,
    /** The name the person must type. */
    val name: String,
    /** An earlier erase deleted the computer but its new one didn't start: erasing again only starts it. */
    val unfinished: Boolean,
) {
    companion object {
        fun parse(o: JsonObject): EraseCheck = EraseCheck(
            o.bool("allowed") == true, o.str("code"), o.str("reason"), o.str("lastBackupAt"), o.str("name").orEmpty(), o.bool("unfinished") == true)
    }
}

internal sealed interface EraseCall<out T> {
    data class Ok<T>(val value: T) : EraseCall<T>

    /** [status] is null when no answer came back. */
    data class Failed(val status: Int?, val code: String?, val message: String?) : EraseCall<Nothing> {
        val signedOut: Boolean get() = status == 401

        /** The erase may have started: no answer, or a server error that doesn't say what happened to the computer. */
        val unclear: Boolean get() = !signedOut && (status == null || (status >= 500 && code !in CLEAR_5XX))
        val text: String get() = message?.takeIf { it.isNotBlank() } ?: "Allternit couldn’t do this. Check again."
    }
}

/** 5xx answers that say what happened to the computer. */
private val CLEAR_5XX = setOf("not_supported", "backup_check_failed", "erase_failed", "erase_unfinished", "erase_unknown")

/** While the new computer starts, the server answers one of these. */
private val STARTING = setOf("erase_running", "busy")
private const val POLL_MS = 30_000L
private const val OFFLINE = "Couldn’t reach Allternit. Check your connection, then check again."
private const val LOST = "We lost the connection before Allternit answered. The erase may have started. Check again to see where it is."
private const val GONE = "This computer’s entry has changed, so your list was reloaded. Open the computer from the list again."

/** Same name, capitals included. Phone keyboards curl quotes and add a space after a word, so those don't count. */
internal fun eraseNameMatches(typed: String, name: String): Boolean {
    fun plain(v: String) = v.replace('\u2018', '\'').replace('\u2019', '\'').replace('\u201C', '"').replace('\u201D', '"').trim()
    return plain(name).isNotEmpty() && plain(typed) == plain(name)
}

/**
 * The erase requests this app has sent. They outlive the card, so closing the sheet never cancels one, and a card opened
 * again joins it. One request per computer at a time: a second call gets the first one's answer. Main thread only.
 */
internal object CloudErase {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val running = mutableMapOf<String, Deferred<EraseCall<Unit>>>()

    fun inFlight(id: String): Deferred<EraseCall<Unit>>? = running[id]

    fun send(id: String, name: String): Deferred<EraseCall<Unit>> {
        running[id]?.let { return it }
        val sent = scope.async(start = CoroutineStart.LAZY) {
            try { AciApi.eraseComputer(id, name) } finally { running.remove(id) }
        }
        running[id] = sent
        sent.start()
        return sent
    }
}

/** What the last erase said when it didn't go through. */
private data class EraseAnswer(val text: String, val code: String? = null, val unclear: Boolean = false, val gone: Boolean = false)

private class StartOverState(private val id: String) {
    var check by mutableStateOf<EraseCheck?>(null)
    var readError by mutableStateOf<EraseCall.Failed?>(null)
    var reading by mutableStateOf(false)
    var sending by mutableStateOf(CloudErase.inFlight(id) != null)
    /** 202: erased, and the new computer is starting. */
    var done by mutableStateOf(false)
    var answer by mutableStateOf<EraseAnswer?>(null)
    var typed by mutableStateOf("")
    private var starting = false

    val running: Boolean get() = done || check?.code == "erase_running"

    /** This server or this computer has no erase, so the card stays away. */
    val hidden: Boolean get() = check?.code == "not_supported" || readError?.status in setOf(404, 405)

    /** Reads the server's state. True when it answered. */
    suspend fun load(onChanged: () -> Unit): Boolean {
        reading = true
        val r = try { AciApi.eraseCheck(id) } finally { reading = false }
        when (r) {
            is EraseCall.Failed -> {
                readError = r
                // A failed poll keeps "being erased" on screen; anything else must not leave an old "allowed" behind.
                if (check?.code != "erase_running") check = null
                if (r.status == 404) onChanged()
                return false
            }
            is EraseCall.Ok -> {
                readError = null
                check = r.value
                if (r.value.code in STARTING) {
                    if (r.value.code == "erase_running") starting = true
                } else if (starting) {
                    starting = false
                    done = false
                    answer = null
                    onChanged()
                }
                return true
            }
        }
    }

    /** Follows one sent erase to its end: the one just started, or the one a closed card left running. */
    suspend fun follow(sent: Deferred<EraseCall<Unit>>, onChanged: () -> Unit) {
        sending = true
        answer = null
        val r = sent.await()
        typed = ""
        when {
            r is EraseCall.Ok -> {
                starting = true
                check = null
                done = true
                sending = false
                onChanged()
                load(onChanged)
            }
            r is EraseCall.Failed && r.status == 404 -> {
                answer = EraseAnswer(GONE, gone = true)
                sending = false
                onChanged()
            }
            r is EraseCall.Failed -> {
                answer = when {
                    r.signedOut -> EraseAnswer("You’re signed out. Sign in to Allternit, then try again. Nothing was erased.")
                    r.unclear -> EraseAnswer(LOST, unclear = true)
                    else -> EraseAnswer(r.text, r.code)
                }
                val read = load(onChanged)
                sending = false
                // Offline, a list reload would replace the list with its own error.
                if (read) onChanged()
            }
        }
    }
}

/** The last card in a cloud computer's Settings. [onChanged] re-reads the computers list: its status or its row id changed. */
@Composable
internal fun StartOverCard(computer: ConsoleComputer, onChanged: () -> Unit, onOpenFiles: () -> Unit) {
    if (computer.kind == "cloud") key(computer.id) { EraseCard(computer, onChanged, onOpenFiles) }
}

@Composable
private fun EraseCard(computer: ConsoleComputer, onChanged: () -> Unit, onOpenFiles: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val changed by rememberUpdatedState(onChanged)
    val st = remember { StartOverState(computer.id) }

    LaunchedEffect(Unit) {
        val sent = CloudErase.inFlight(computer.id)
        if (sent != null) st.follow(sent) { changed() } else st.load { changed() }
    }
    LaunchedEffect(st.running, st.sending) {
        while (st.running && !st.sending) {
            delay(POLL_MS)
            if (lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED)) st.load { changed() }
        }
    }

    val check = st.check
    val answer = st.answer
    val readError = st.readError
    if (st.hidden && answer == null) return
    val finishing = check?.unfinished == true

    @Composable
    fun checkAgain() = AciPillButton(if (st.reading) "Checking…" else "Check again", "aciConsoleEraseCheck") {
        if (!st.reading) { st.answer = null; scope.launch { st.load { changed() } } }
    }

    CCard {
        CTitle(if (finishing) "Finish the erase" else "Start over")
        if (!finishing && !st.running && answer?.gone != true) {
            CText("Erase deletes every file and sign-in on this computer, then starts a fresh one with the same size and city.")
        }
        Column(Modifier.fillMaxWidth().semantics { liveRegion = LiveRegionMode.Polite }.testTag("aciConsoleStartOver"), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            when {
                st.sending -> EraseNote(busy = true) {
                    CText(if (finishing) "Starting the new computer…" else "Erasing…", color = c.textPrimary)
                    CText("This can take a minute. It keeps going if you leave this page.")
                }
                answer?.gone == true -> EraseNote { CText(answer.text) }
                st.running -> {
                    val unknown = !st.done && answer?.code == "erase_unknown"
                    EraseNote(busy = !unknown, warn = unknown) {
                        CText(when {
                            st.done -> "Erased. The new computer is starting. This takes a few minutes."
                            unknown -> answer?.text.orEmpty()
                            else -> check?.reason ?: "This computer is being erased. Its new one takes a few minutes to start."
                        })
                    }
                    checkAgain()
                }
                check == null && readError == null && answer == null -> CText("Checking…")
                check == null || (answer?.unclear == true && check.allowed) -> {
                    EraseNote {
                        CText(answer?.text ?: when {
                            readError?.signedOut == true -> "You’re signed out. Sign in to Allternit, then check again."
                            readError == null || readError.status == null -> OFFLINE
                            else -> readError.text
                        })
                    }
                    checkAgain()
                }
                else -> EraseForm(st, computer, check, answer, finishing, onOpenFiles, { checkAgain() }) {
                    val sent = CloudErase.send(computer.id, check.name)
                    scope.launch { st.follow(sent) { changed() } }
                }
            }
        }
    }
}

/** Warning, last backup, the name to type, then the hold. */
@Composable
private fun EraseForm(
    st: StartOverState, computer: ConsoleComputer, check: EraseCheck, answer: EraseAnswer?, finishing: Boolean,
    onOpenFiles: () -> Unit, checkAgain: @Composable () -> Unit, erase: () -> Unit,
) {
    val c = AllternitTheme.colors
    if (finishing) {
        val what = answer?.takeIf { it.code == "erase_unfinished" }?.text ?: "This computer was erased and its files are gone, but its new one didn’t start."
        EraseNote(warn = true) { CText("$what Finishing only starts the new computer. Nothing more is deleted.") }
    } else {
        val files = !computer.runtimeId.isNullOrBlank()
        EraseNote(warn = true) {
            Text("This can’t be undone. Download what you need first.", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
            CText((if (files) "In Files, select a file, then Save to this phone. Zip a folder first." else "Open this computer and save your files somewhere else.") +
                " Its backups can’t be used after an erase.")
            if (files) AciPillButton("Open Files", "aciConsoleEraseFiles") { onOpenFiles() }
        }
        val backup = when {
            check.lastBackupAt != null -> "Last backup: ${consoleWhen(check.lastBackupAt)} (${consoleAgo(check.lastBackupAt)})."
            check.code == "no_recent_backup" -> "Last backup: none yet."
            else -> null
        }
        if (backup != null) CText(backup, size = 12)
    }
    if (answer != null && answer.code != "erase_unfinished" && answer.text != check.reason) CText(answer.text, color = AllternitStatic.StatusError)
    val matches = eraseNameMatches(st.typed, check.name)
    if (check.allowed) {
        val wrong = !matches && st.typed.trim().isNotEmpty() && st.typed.trim().length >= check.name.trim().length
        Text(buildAnnotatedString {
            append("Type ")
            withStyle(SpanStyle(fontWeight = FontWeight.SemiBold)) { append(check.name) }
            append(if (finishing) " to finish" else " to erase it")
        }, color = c.textPrimary, fontSize = 13.sp)
        OutlinedTextField(
            st.typed, { st.typed = it }, label = { Text("Computer name") }, singleLine = true, isError = wrong,
            supportingText = if (wrong) ({ Text("That isn’t the name. Capitals count.") }) else null,
            keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.None, autoCorrectEnabled = false),
            modifier = Modifier.fillMaxWidth().testTag("aciConsoleEraseName"),
        )
    } else CText(check.reason ?: "This computer can’t be erased right now.", color = c.textPrimary)
    // deferDelete = false: an erase is never queued behind an Undo. It runs only from this hold.
    HoldButton(if (finishing) "Hold to finish" else "Hold to erase", "aciConsoleHoldErase", danger = !finishing,
        enabled = check.allowed && matches, deferDelete = false, onHeld = erase)
    if (!check.allowed) checkAgain()
}

@Composable
private fun EraseNote(warn: Boolean = false, busy: Boolean = false, content: @Composable ColumnScope.() -> Unit) {
    val c = AllternitTheme.colors
    Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.textPrimary.copy(alpha = 0.06f)).padding(12.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        if (busy) CircularProgressIndicator(Modifier.size(16.dp), color = c.textSecondary, strokeWidth = 2.dp)
        else if (warn) Icon(painterResource(DesignR.drawable.ph_warning_fill), null, tint = AllternitStatic.StatusWarning, modifier = Modifier.size(16.dp))
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(8.dp), content = content)
    }
}
