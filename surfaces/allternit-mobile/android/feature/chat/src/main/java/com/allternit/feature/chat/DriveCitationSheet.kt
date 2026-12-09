package com.allternit.feature.chat

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.auth.AuthState

val LocalDriveCitationBackend = staticCompositionLocalOf<ChatBackend?> { null }

@Composable
internal fun DriveCitationSheet(ref: DriveCitation, backend: ChatBackend?, onClose: () -> Unit) {
    val auth by AllternitAuth.state.collectAsState()
    val currentAccount = (auth as? AuthState.SignedIn)?.account?.userId
    val openingAccount = remember(ref) { driveCitationAccount() }
    var result by remember(ref) { mutableStateOf<DriveCitationResult?>(null) }
    var retry by remember(ref) { mutableIntStateOf(0) }
    var latest by remember(ref, currentAccount, retry) { mutableStateOf(false) }
    var fullText by remember(ref, currentAccount, retry) { mutableStateOf(false) }
    val sameOwner = openingAccount != null && currentAccount == openingAccount
    LaunchedEffect(ref, backend, currentAccount, retry) {
        result = null
        result = when {
            !sameOwner -> DriveCitationResult.Unavailable("Sign in with the account that opened this citation. No account has been switched.")
            backend == null -> DriveCitationResult.Unavailable("The original runtime connection is unavailable on this screen.")
            else -> kotlinx.coroutines.withTimeoutOrNull(15_000) { backend.readDriveCitation(ref, openingAccount!!) }
                ?: DriveCitationResult.Unavailable("Reading the original source took too long. Check that computer and retry; no other source has been substituted.")
        }
    }
    // A switched account never renders text retained by an in-flight or prior read.
    val visible = if (sameOwner) result else DriveCitationResult.Unavailable("The account changed or signed out. Close this citation and use its original account.")
    androidx.compose.ui.window.Dialog(onDismissRequest = onClose, properties = androidx.compose.ui.window.DialogProperties(usePlatformDefaultWidth = false)) {
        Surface(Modifier.fillMaxSize()) {
            Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding().padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text("Drive source", style = MaterialTheme.typography.titleLarge)
                TextButton(onClick = onClose, modifier = Modifier.heightIn(min = 48.dp)) { Text("Close source") }
                Column(Modifier.weight(1f).verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    when (val value = visible) {
                        null -> { CircularProgressIndicator(); Text("Reading the original owned source…", modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite }) }
                        is DriveCitationResult.Unavailable -> {
                            Text(value.message, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite })
                            if (backend != null && sameOwner && ref.runtimeId != "local") TextButton(onClick = { retry++ }, modifier = Modifier.heightIn(min = 48.dp)) { Text("Retry original source") }
                        }
                        is DriveCitationResult.Verified -> {
                            Text(value.name)
                            Text("Matches the text used in this citation · lines ${ref.firstLine}–${ref.lastLine}")
                            if (value.truncated) Text("The original read was a bounded preview.")
                            SelectionContainer { Text(value.lines.mapIndexed { index, line -> "${value.firstLine + index}  $line" }.joinToString("\n"), fontFamily = FontFamily.Monospace) }
                            if (value.requestedLineCount > value.lines.size) Text("Shortened preview · showing ${value.lines.size} of ${value.requestedLineCount} cited lines.")
                            if (!fullText) TextButton(onClick = { fullText = true }, modifier = Modifier.heightIn(min = 48.dp)) { Text("Show full returned text") }
                            else SelectionContainer { Text(value.fullReturnedText, fontFamily = FontFamily.Monospace) }
                        }
                        is DriveCitationResult.Changed -> {
                            Text(value.name)
                            Text("This file has changed since the answer read it. The cited lines have not been substituted.", modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite })
                            if (!latest) TextButton(onClick = { latest = true }, modifier = Modifier.heightIn(min = 48.dp)) { Text("Show latest text") }
                            else {
                                Text("Latest read · does not verify the answer's citation")
                                if (value.truncated) Text("This latest read is truncated.")
                                SelectionContainer { Text(value.latestText, fontFamily = FontFamily.Monospace) }
                            }
                        }
                    }
                }
            }
        }
    }
}
