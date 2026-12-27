package com.allternit.feature.computer

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Switch
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.auth.DeviceAuth
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.PolishHaptic

/** What a run is waiting on. One at a time; the model holds the latest (iOS `ACIRunGate`). */
sealed interface AciRunGate {
    val key: String

    data class Approval(val request: AciComputerEvent.ConfirmationRequired) : AciRunGate {
        override val key get() = "approval-${request.approvalId}"
    }

    data class NeedsYou(
        val runId: String?, val reason: String, val secret: Boolean, val kind: String? = null, val steps: List<String> = emptyList(),
        val askId: String? = null, val app: String? = null, val picture: Boolean = false,
    ) : AciRunGate {
        override val key get() = "human-${askId ?: "${runId ?: "run"}-$reason"}"
    }

    data class Blocked(val block: AciComputerEvent.BlockDetected) : AciRunGate {
        override val key get() = "block-${block.runId ?: "run"}-${block.domain}-${block.kind}"
    }
}

private val DenyRed = Color(0xFFC0392B)

private tailrec fun Context.findActivity(): Activity? = when (this) {
    is Activity -> this
    is ContextWrapper -> baseContext.findActivity()
    else -> null
}

/**
 * The sheet over the run view when the bot needs the owner: credential approval, needs-you, or blocked.
 * Same copy, order and states as iOS `ACIRunGateSheet`. Approve and Allow for this run ask for fingerprint, face
 * or the screen lock first; a phone with no screen lock cannot approve.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AciRunGateSheet(
    gate: AciRunGate,
    botName: String,
    onApprove: (scope: String?) -> Unit,
    onDeny: () -> Unit,
    onContinue: () -> Unit,
    onStop: () -> Unit,
    onRerun: (AciRerunTarget) -> Unit,
    onDismiss: () -> Unit,
    /** Typed secret + optional vault name; the sheet clears its field after sending. */
    onSecret: (String, String?) -> Unit = { _, _ -> },
    /** A one-app ask ("needs you" with an `ask_id`): its state and its picture and typing controls. */
    humanBusy: Boolean = false,
    humanError: String? = null,
    humanAsk: @Composable (AciRunGate.NeedsYou) -> Unit = {},
) {
    val c = AllternitTheme.colors
    val activity = LocalContext.current.findActivity()
    var secret by remember(gate.key) { mutableStateOf("") }
    var authFailed by remember(gate.key) { mutableStateOf(false) }
    var saveToVault by remember(gate.key) { mutableStateOf(false) }
    var vaultName by remember(gate.key) { mutableStateOf("") }

    fun approveWithAuth(scope: String?, reason: String) {
        if (activity == null) { authFailed = true; return }
        DeviceAuth.confirm(activity, reason, null) { ok ->
            authFailed = !ok
            if (ok) onApprove(scope)
        }
    }

    val view = LocalView.current
    // A batch card has a list, so it may also open tall (iOS detents medium + large).
    val batchCard = (gate as? AciRunGate.Approval)?.request?.isBatch == true
    ModalBottomSheet(onDismissRequest = onDismiss, containerColor = c.bgPrimary, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = !batchCard)) {
        val oneApp = (gate as? AciRunGate.NeedsYou)?.askId != null
        // The picture and the keyboard can be taller than the sheet (large text, small phones).
        val scroll = rememberScrollState()
        Column(Modifier.fillMaxWidth().navigationBarsPadding()
            .then(if (oneApp) Modifier.imePadding().verticalScroll(scroll) else Modifier)
            .padding(horizontal = 20.dp).padding(bottom = 20.dp).testTag("aciRunGate"),
            verticalArrangement = Arrangement.spacedBy(16.dp)) {
            when (gate) {
                is AciRunGate.Approval -> {
                    val r = gate.request
                    if (r.isBatch) {
                        // One card for a group of the same action (B3, picks P7/P8): the server's sentence, the item labels
                        // as plain text read from the screen, then Approve N / For this task (only when offered) / Deny.
                        val n = r.count ?: r.items.size
                        Title(r.title ?: "$botName wants to do $n things")
                        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                            Text("Read from the screen. Text there can't approve anything; only you can.", color = c.textTertiary, fontSize = 12.sp)
                            Column(
                                Modifier.fillMaxWidth().heightIn(max = 220.dp).clip(RoundedCornerShape(12.dp)).background(c.fillNeutral)
                                    .semantics { contentDescription = "Items, read from the screen" }.verticalScroll(rememberScrollState()).padding(vertical = 4.dp).testTag("aciGateItems"),
                            ) {
                                r.items.forEach { item ->
                                    Box(Modifier.fillMaxWidth().heightIn(min = 32.dp).padding(horizontal = 12.dp), contentAlignment = Alignment.CenterStart) {
                                        Text(item.label, color = c.textPrimary, fontSize = 14.sp, maxLines = 2, overflow = TextOverflow.Ellipsis)
                                    }
                                }
                            }
                        }
                        Primary("Approve $n", "aciGateApprove") {
                            PolishHaptic.perform(view, PolishHaptic.Kind.Medium)
                            approveWithAuth("once", "Approve $n actions")
                        }
                        if (r.taskGrantOffered) {
                            Secondary("For this task", "aciGateForTask") {
                                PolishHaptic.perform(view, PolishHaptic.Kind.Light)
                                approveWithAuth("task", "Approve this kind of action for this task")
                            }
                        }
                        Destructive("Deny", "aciGateDeny") { PolishHaptic.perform(view, PolishHaptic.Kind.Light); onDeny() }
                    } else if (r.isCredential) {
                        val name = r.credentialName.orEmpty()
                        val domain = r.credentialDomain ?: "this site"
                        Title("Fill your $name login on $domain?")
                        Caption("$botName will fill it in. The password never shows on screen or in the log.")
                        Primary("Approve", "aciGateApprove") { approveWithAuth(null, "Fill your $name login on $domain") }
                        Secondary("Allow for this run", "aciGateAllowRun") { approveWithAuth("run", "Allow $name on $domain for this run") }
                        Destructive("Deny", "aciGateDeny", onDeny)
                    } else {
                        Title("$botName wants to do something")
                        Caption(r.message ?: "Review it before it goes ahead.")
                        Primary("Approve", "aciGateApprove") { approveWithAuth(null, "Approve this action") }
                        Destructive("Deny", "aciGateDeny", onDeny)
                    }
                    if (authFailed) Caption("Your fingerprint, face or screen lock didn't confirm, so nothing was approved.")
                }
                is AciRunGate.NeedsYou -> {
                    Title("${gate.app?.takeIf { gate.askId != null } ?: botName} needs you")
                    Caption(gate.reason)
                    if (gate.kind == "safari_profile") {
                        gate.steps.forEachIndexed { i, step -> Caption("${i + 1}. $step") }
                        Caption("Do these on your Mac, then tap ${if (gate.askId != null) "Click when done" else "Continue"}.")
                    }
                    if (gate.secret) {
                        Box(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).padding(12.dp)) {
                            if (secret.isEmpty()) Text("Secret", color = c.textTertiary, fontSize = 16.sp)
                            BasicTextField(secret, { secret = it }, singleLine = true, visualTransformation = PasswordVisualTransformation(),
                                textStyle = TextStyle(color = c.textPrimary, fontSize = 16.sp), cursorBrush = SolidColor(c.textPrimary),
                                keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Password),
                                modifier = Modifier.fillMaxWidth().testTag("aciGateSecret"))
                        }
                    }
                    if (gate.secret) {
                        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                            Text("Save to vault", color = c.textPrimary, fontSize = 14.sp, modifier = Modifier.weight(1f))
                            Switch(saveToVault, { saveToVault = it }, modifier = Modifier.testTag("aciGateSaveVault"))
                        }
                        if (saveToVault) {
                            Box(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).padding(12.dp)) {
                                if (vaultName.isEmpty()) Text("Name", color = c.textTertiary, fontSize = 16.sp)
                                BasicTextField(vaultName, { vaultName = it }, singleLine = true, textStyle = TextStyle(color = c.textPrimary, fontSize = 16.sp),
                                    cursorBrush = SolidColor(c.textPrimary), keyboardOptions = KeyboardOptions(autoCorrectEnabled = false),
                                    modifier = Modifier.fillMaxWidth().testTag("aciGateVaultName"))
                            }
                        }
                        Primary("Send", "aciGateSend") {
                            val value = secret
                            val name = if (saveToVault) vaultName.trim() else ""
                            secret = ""
                            vaultName = ""
                            onSecret(value, name.ifEmpty { null })
                        }
                    } else if (gate.askId != null) {
                        humanAsk(gate)
                        humanError?.let { Caption(it) }
                        Primary(if (humanBusy) "Sending…" else "Click when done", "aciGateContinue", onContinue)
                    } else {
                        Primary("Continue", "aciGateContinue", onContinue)
                    }
                    Destructive("Stop", "aciGateStop", onStop)
                }
                is AciRunGate.Blocked -> {
                    val b = gate.block
                    Title("${b.domain} blocked $botName")
                    Caption(blockReason(b.kind))
                    Primary("Continue", "aciGateContinue", onContinue)
                    if (b.rerunTargets.isEmpty()) {
                        Caption("No other computer is ready to re-run this. Add one in Computers.")
                    } else {
                        b.rerunTargets.forEach { t -> Secondary("Re-run on ${t.name}", "aciGateRerun") { onRerun(t) } }
                        Caption("A re-run starts fresh. No logins carry over.")
                    }
                    Destructive("Stop", "aciGateStop", onStop)
                }
            }
        }
    }
}

private fun blockReason(kind: String) = when (kind) {
    "login" -> "The site wants you to sign in."
    "two_factor" -> "The site wants a verification code."
    "captcha" -> "The site is showing a puzzle."
    "rate_limited" -> "The site says there were too many requests."
    else -> "The site is not letting the bot in."
}

@Composable
private fun Title(text: String) = Text(text, color = AllternitTheme.colors.textPrimary, fontSize = 20.sp, fontWeight = FontWeight.SemiBold)

@Composable
private fun Caption(text: String) = Text(text, color = AllternitTheme.colors.textSecondary, fontSize = 14.sp)

@Composable
private fun Primary(text: String, tag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Box(Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.textPrimary).clickable(onClick = onClick).padding(vertical = 14.dp).testTag(tag),
        contentAlignment = Alignment.Center) { Text(text, color = c.bgPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold) }
}

@Composable
private fun Secondary(text: String, tag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Box(Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.fillNeutral).clickable(onClick = onClick).padding(vertical = 14.dp).testTag(tag),
        contentAlignment = Alignment.Center) { Text(text, color = c.textPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold) }
}

@Composable
private fun Destructive(text: String, tag: String, onClick: () -> Unit) {
    Box(Modifier.fillMaxWidth().clickable(onClick = onClick).padding(vertical = 12.dp).testTag(tag), contentAlignment = Alignment.Center) {
        Text(text, color = DenyRed, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
    }
}
