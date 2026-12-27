package com.allternit.feature.shell.firstrun

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.time.Instant
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

private sealed interface AddPhase {
    data object Name : AddPhase
    data object Starting : AddPhase
    data class Vendor(val login: ConnLogin) : AddPhase
    data object Done : AddPhase
    data class Failed(val message: String) : AddPhase
}

/** Outlives the sheet, so an unfinished account is still removed after a swipe down. */
private val cleanup = CoroutineScope(SupervisorJob() + Dispatchers.IO)

/** `providers/:id/accounts…`: its login is `{url, code, needsCode}`, mapped onto the connect kit's. */
private fun cliLogin(login: JsonElement?): ConnLogin? {
    if (login.obj() == null) return null
    val url = login["url"].str()
    val code = login["code"].str()
    if (url == null && code == null) return null
    val kind = if (login["needsCode"].bool() == true) "link_paste" else "device_code"
    return ConnLogin(kind, code, url, null, null, true)
}

/** Removes an account this sheet made whose sign-in never finished; one that did finish stays. */
private suspend fun discard(base: String) {
    try {
        if (SetupHttp.v1("GET", "$base/status")["status"].str() != "success") SetupHttp.v1("DELETE", base)
    } catch (e: CancellationException) {
        throw e
    } catch (_: Exception) {
        // It stays in the list as "Needs sign-in".
    }
}

private fun addError(e: Exception): String = when ((e as? SetupError)?.code) {
    "label_taken" -> "That name is already used. Pick another."
    "invalid_label" -> "Pick a name of up to 60 characters, other than \"default\"."
    "single_account_only" -> "This tool keeps one account."
    "network" -> "No connection. Try again."
    "gizzi_update_needed" -> "Update Allternit on that computer first."
    else -> "The sign-in could not start. Try again."
}

/**
 * A subscription tool's sign-in: with no [accountId] a name, then a new login; with one, that existing account again
 * ("default" is the computer's own login). Only an account made here is ever removed.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun AddCliAccountSheet(provider: String, vendor: String, accountId: String?, onDone: () -> Unit, onDismiss: () -> Unit) {
    val c = setupColors
    val scope = rememberCoroutineScope()
    var name by remember { mutableStateOf("") }
    val adding = accountId == null
    var phase by remember { mutableStateOf<AddPhase>(if (adding) AddPhase.Name else AddPhase.Starting) }
    var attempt by remember { mutableIntStateOf(if (adding) 0 else 1) }
    // `providers/:id/accounts/:acc` of an account this sheet made. Never set for an existing one.
    var base by remember { mutableStateOf<String?>(null) }
    // Where the running sign-in takes a pasted code.
    var codePath by remember { mutableStateOf<String?>(null) }
    var opened by remember { mutableStateOf(false) }
    var submitting by remember { mutableStateOf(false) }
    var refused by remember { mutableStateOf(false) }

    DisposableEffect(Unit) {
        onDispose {
            val unfinished = base?.takeIf { phase != AddPhase.Done }
            if (unfinished != null) cleanup.launch { discard(unfinished) }
        }
    }

    LaunchedEffect(attempt) {
        if (attempt == 0) return@LaunchedEffect
        phase = AddPhase.Starting
        opened = false
        submitting = false
        refused = false
        codePath = null
        try {
            // Retry: the unfinished account goes first, or its name would still be taken.
            base?.let { discard(it) }
            base = null
            // "default" goes here too: `providers/:id/connect` is setup's route and would change the default brain.
            val start = if (accountId == null) "providers/$provider/accounts" else "providers/$provider/accounts/$accountId/connect"
            val started = SetupHttp.v1("POST", start, buildJsonObject {
                if (adding) put("label", name.trim())
                put("remote", true)
            })
            val state = started["status"].str()
            if (state == "not_installed") {
                phase = AddPhase.Failed("$vendor isn't installed on your computer.")
                return@LaunchedEffect
            }
            if (state == "already_connected") {
                phase = AddPhase.Done
                onDone()
                return@LaunchedEffect
            }
            val account = if (adding) started["account"]["id"].str() else accountId
            if (account == null) {
                phase = AddPhase.Failed("The sign-in could not start. Try again.")
                return@LaunchedEffect
            }
            val path = "providers/$provider/accounts/$account"
            if (adding) base = path
            codePath = "$path/connect/code"
            var login = cliLogin(started["login"])
            login?.let { phase = AddPhase.Vendor(it) }
            var misses = 0
            // 2 s apart for 15 minutes, the longest a vendor code lasts.
            repeat(450) {
                delay(2000)
                if (refused) { phase = AddPhase.Failed("The code wasn't accepted. Try again."); return@LaunchedEffect }
                // A poll can fail while the person is in the browser.
                val poll = try {
                    SetupHttp.v1("GET", "$path/status")
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    if (++misses >= 30) { phase = AddPhase.Failed(addError(e)); return@LaunchedEffect }
                    return@repeat
                }
                misses = 0
                when (poll["status"].str()) {
                    "success" -> {
                        phase = AddPhase.Done
                        onDone()
                        return@LaunchedEffect
                    }
                    "pending" -> cliLogin(poll["login"])?.let { next ->
                        if (next != login) { login = next; phase = AddPhase.Vendor(next) }
                    }
                    else -> { phase = AddPhase.Failed("The sign-in didn't finish. Try again."); return@LaunchedEffect }
                }
            }
            phase = AddPhase.Failed("The sign-in timed out. Try again.")
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            val error = e as? SetupError
            when {
                error?.code == "already_signed_in" -> { phase = AddPhase.Done; onDone() }
                // An older server has no route to sign an account in again.
                !adding && error?.status == 404 -> phase = AddPhase.Failed("Needs sign-in")
                else -> phase = AddPhase.Failed(addError(e))
            }
            Unit
        }
    }

    fun submitCode(raw: String) {
        val value = raw.trim()
        val path = codePath ?: return
        if (value.isEmpty()) return
        submitting = true
        scope.launch {
            try {
                SetupHttp.v1("POST", path, buildJsonObject { put("code", value) })
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                // The sign-in is no longer waiting: stop polling and offer a fresh start.
                submitting = false
                refused = true
            }
        }
    }

    ModalBottomSheet(
        onDismissRequest = onDismiss,
        sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true),
        containerColor = c.bg,
        shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp),
    ) {
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp).padding(bottom = 20.dp)
                .navigationBarsPadding().testTag("addCliAccountSheet"),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(if (adding) "Add a $vendor account" else "Sign in to $vendor", fontSize = 17.sp, fontWeight = FontWeight.SemiBold, color = c.ink)
            when (val p = phase) {
                AddPhase.Name -> {
                    Text("Name it so you can tell your accounts apart.", fontSize = 13.5.sp, color = c.sub)
                    BasicTextField(
                        value = name, onValueChange = { name = it.take(60) }, singleLine = true,
                        textStyle = TextStyle(fontSize = 15.sp, color = c.ink), cursorBrush = SolidColor(c.ink),
                        modifier = Modifier.fillMaxWidth().background(c.card, RoundedCornerShape(10.dp))
                            .border(1.dp, c.line, RoundedCornerShape(10.dp)).padding(horizontal = 12.dp, vertical = 14.dp)
                            .semantics { contentDescription = "Account name" },
                        decorationBox = { inner -> Box { if (name.isEmpty()) Text("Work", fontSize = 15.sp, color = c.mut); inner() } },
                    )
                    SetupPrimaryButton("Continue", Modifier.heightIn48(), enabled = name.isNotBlank()) { attempt += 1 }
                }
                AddPhase.Starting -> Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 2.dp, color = c.sub)
                    Text("Getting your $vendor sign-in ready…", fontSize = 13.5.sp, color = c.sub)
                }
                is AddPhase.Vendor -> VendorLoginCard(p.login, vendor, opened, submitting, Instant.now(), onOpened = { opened = true }, onCode = ::submitCode)
                AddPhase.Done -> Text("Signed in. This thread stays on its current account until you pick another.", fontSize = 14.sp, color = c.okFg)
                is AddPhase.Failed -> {
                    Text(p.message, fontSize = 13.5.sp, color = c.errFg)
                    SetupPrimaryButton("Retry", Modifier.heightIn48()) { attempt += 1 }
                }
            }
            SetupGhostButton(if (phase == AddPhase.Done) "Done" else "Cancel", Modifier.heightIn48(), onClick = onDismiss)
        }
    }
}

private fun Modifier.heightIn48(): Modifier = heightIn(min = 48.dp)
