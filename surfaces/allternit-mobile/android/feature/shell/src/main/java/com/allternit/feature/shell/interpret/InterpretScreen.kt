package com.allternit.feature.shell.interpret

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.PixelWordmark
import com.allternit.core.design.rememberReducedMotion
import kotlinx.coroutines.delay

/** Process-local inbox only. The owning activity retains granted content permissions. */
internal object InterpretInbox {
    var uri by mutableStateOf<Uri?>(null)
    var text by mutableStateOf<String?>(null)
    private var owner: String? = null
    fun claim(user: String) { if (owner != null && owner != user) { uri = null; text = null }; owner = user }
    fun clear(user: String) { if (owner == user) { uri = null; text = null; owner = null; request = 0 } }
    var request by mutableStateOf(0)
    fun accept(intent: Intent): Boolean {
        val direct = intent.action == Intent.ACTION_VIEW && intent.data?.let { it.scheme == "allternit" && it.host == "interpret" } == true
        val shared = intent.action == Intent.ACTION_SEND && intent.getBooleanExtra("interpret", false)
        if (!direct && !shared) return false
        @Suppress("DEPRECATION")
        val source = if (shared) intent.getParcelableExtra<Uri>(Intent.EXTRA_STREAM) else null
        uri = source?.takeIf { it.scheme == "content" }
        text = intent.getStringExtra(Intent.EXTRA_TEXT)?.take(8000)
        request++
        return true
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun InterpretScreen(state: InterpretState, onClose: () -> Unit) {
    fun label(key: String) = interpretLabel(state.language, key)
    val context = LocalContext.current
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val reduced = rememberReducedMotion()
    var show by remember { mutableStateOf(false) }
    var languageMenu by remember { mutableStateOf(false) }
    var sourceMenu by remember { mutableStateOf(false) }
    var details by remember { mutableStateOf(false) }
    var showText by remember(state) { mutableStateOf(false) }
    var selectedText by remember(state) { mutableStateOf("") }
    var joinMenu by remember { mutableStateOf(false) }
    var guestMenu by remember { mutableStateOf(false) }
    var inviteMenu by remember { mutableStateOf(false) }
    var joinId by remember { mutableStateOf("") }
    var joinSecret by remember { mutableStateOf("") }
    var otherLanguage by remember { mutableStateOf("so") }
    var microphonePin by rememberSaveable(state) { mutableStateOf(-1) }
    var cameraPermissionPin by rememberSaveable(state) { mutableStateOf(-1) }
    var cameraPin by rememberSaveable(state) { mutableStateOf(-1) }
    var pickerPin by rememberSaveable(state) { mutableStateOf(-1) }
    var mutation by remember { mutableStateOf<String?>(null) }
    var cameraUri by rememberSaveable(state) { mutableStateOf<Uri?>(null) }
    var cameraFilePath by rememberSaveable(state) { mutableStateOf<String?>(null) }
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null && state.isNavigationCurrent(pickerPin)) {
            runCatching { context.contentResolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION) }
            state.retainGrant(uri)
            state.run { state.attach(uri) }
        } else if (state.isNavigationCurrent(pickerPin)) state.notice = "Selection cancelled. Your attached sources are kept."
    }
    val camera = rememberLauncherForActivityResult(ActivityResultContracts.TakePicture()) { success ->
        val uri = cameraUri
        if (success && uri != null && state.isNavigationCurrent(cameraPin)) state.run { try { state.attach(uri) } finally { cameraFilePath?.let { java.io.File(it).delete() }; cameraFilePath = null } }
        else { cameraFilePath?.let { java.io.File(it).delete() }; cameraFilePath = null; if (state.isNavigationCurrent(cameraPin)) state.notice = "Camera cancelled. Your sources are kept." }
    }
    fun launchCamera() {
        val directory = java.io.File(context.cacheDir, "interpret-camera").apply { mkdirs() }
        val file = java.io.File.createTempFile("interpret-camera-", ".jpg", directory)
        cameraFilePath = file.absolutePath; state.temporaryFiles.add(file); cameraPin = state.navigationGeneration
        val uri = androidx.core.content.FileProvider.getUriForFile(context, "${context.packageName}.interpret.files", file)
        cameraUri = uri
        try { camera.launch(uri) } catch (_: Exception) { file.delete(); state.notice = "Camera unavailable. Use Photos or files." }
    }
    val cameraPermission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted && state.isCurrent(cameraPermissionPin)) launchCamera() else if (state.isCurrent(cameraPermissionPin)) state.notice = "Camera access was denied. You can still choose Photos or files."
    }
    val microphone = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted && state.isCurrent(microphonePin)) {
            try {
                InterpretForegroundService.start(context) // from the person's Talk tap, after mic permission
                if (!state.recordedFallback && !state.liveReady) state.run { state.connectLive(startListening = true) }
                else state.startTalking()
            } catch (e: Exception) { state.notice = e.message }
        } else if (state.isCurrent(microphonePin)) state.notice = "Microphone access was denied. You can type or show a source. Enable access in Android Settings to talk."
    }
    DisposableEffect(lifecycle, state) {
        state.enter()
        val observer = LifecycleEventObserver { _, event ->
            // A running Interpret foreground service keeps the session alive with the screen off.
            if (event == Lifecycle.Event.ON_STOP && !InterpretForegroundService.running) state.background()
            if (event == Lifecycle.Event.ON_RESUME) state.run { state.refresh() }
        }
        lifecycle.addObserver(observer)
        onDispose {
            InterpretForegroundService.stop(context)
            lifecycle.removeObserver(observer); state.leave()
        }
    }
    LaunchedEffect(state) { state.loadProfile() }
    LaunchedEffect(state.recording) { InterpretForegroundService.setTalking(state.recording) }
    LaunchedEffect(Unit) { show = true; state.run { state.refresh() } }
    LaunchedEffect(state.recording, state.liveInput) { if (state.recording && !state.liveInput) { delay(30000); if (state.recording) state.finishRecording() } }
    LaunchedEffect(InterpretInbox.request) {
        InterpretInbox.text?.let { state.draft = it; InterpretInbox.text = null }
        InterpretInbox.uri?.let { uri ->
            // Wait for initial capability/session recovery before attaching shared data.
            while (state.busy) delay(100)
            InterpretInbox.uri = null
            state.run { state.attach(uri) }
        }
    }
    BackHandler { state.background(); onClose() }
    if (state.setup != null) InterpretSetupHost(state) else CompositionLocalProvider(LocalLayoutDirection provides if (state.language == "ar") LayoutDirection.Rtl else LayoutDirection.Ltr) {
        AnimatedVisibility(show, enter = if (reduced) fadeIn(tween(100)) else fadeIn(tween(200)) + scaleIn(initialScale = .98f, animationSpec = spring(dampingRatio = .9f, stiffness = 380f)), exit = fadeOut(tween(100))) {
            Column(Modifier.fillMaxSize().background(AllternitTheme.colors.bgPrimary).statusBarsPadding().navigationBarsPadding().imePadding().verticalScroll(rememberScrollState()).padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    TextButton(onClick = { state.background(); onClose() }) { Text(label("Home")) }
                    PixelWordmark(height = 16.dp)
                    TextButton(onClick = { languageMenu = true }, enabled = !state.recording && !state.busy) { Text(interpretLanguages.getValue(state.language)) }
                }
                Text(com.allternit.feature.chat.voice.SpeechCatalog.name, style = MaterialTheme.typography.headlineMedium)
                Text(label("Speak a question, show something, or share it here."), style = MaterialTheme.typography.bodyLarge)
                TextButton(onClick = { state.openHumanHelp() }) { Text(if (state.language == "so") "Turjubaan" else "Human interpreter · browser") }
                TextButton(onClick = { showText = true }, enabled = state.canAttach && !state.busy) { Text(if (state.language == "so") "Ku dar qoraal" else "Paste text") }
                TextButton(onClick = { state.openDeviceCheck() }, enabled = !state.busy) { Icon(painterResource(com.allternit.core.design.R.drawable.ph_speaker_high), null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(label("Device check")) }
                TextButton(onClick = { details = !details }) { Text(label("Details")) }
                if (details) {
                    Text("Talk: ${state.reason("stt")}\nProvisional captions: ${state.reason("liveStt")}\nText: ${state.reason("text")}\nVoice output: ${state.reason("tts")}", style = MaterialTheme.typography.bodySmall)
                    Row {
                        Checkbox(state.recordedFallback, { state.cancelInput(); state.recordedFallback = it })
                        Text("Use recorded fallback if live device capture is unsupported")
                    }
                }
                state.notice?.let { Text(interpretNotice(state.language, it, details), modifier = Modifier.fillMaxWidth().semantics { liveRegion = LiveRegionMode.Polite }, color = AllternitTheme.colors.textSecondary) }
                if (state.busy) { LinearProgressIndicator(Modifier.fillMaxWidth()); Text(label("Working… Your sources are kept.")) }
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(onClick = { sourceMenu = true }, enabled = !state.busy && state.canAttach) { Icon(painterResource(com.allternit.core.design.R.drawable.ph_image), null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(label("Show")) }
                    Button(onClick = {
                        if (state.recording) state.finishRecording()
                        else if (state.ready("stt")) { microphonePin = state.generation; microphone.launch(Manifest.permission.RECORD_AUDIO) }
                        else state.notice = state.reason("stt")
                    }, enabled = (!state.busy || state.liveReady || state.recording)) { Icon(painterResource(com.allternit.core.design.R.drawable.ph_microphone), null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(label(if (state.recording) "Finish" else "Talk")) }
                    OutlinedButton(onClick = { pickerPin = state.navigationGeneration; picker.launch(arrayOf("image/*", "video/mp4", "video/webm", "application/pdf", "text/plain")) }, enabled = !state.busy && state.canAttach) { Icon(painterResource(com.allternit.core.design.R.drawable.ph_export), null, Modifier.size(18.dp)); Spacer(Modifier.width(6.dp)); Text(label("Share")) }
                }
                Text(if (!state.recordedFallback) "Live voice · listening continues after each utterance. Finish pauses listening. Input and speech output run independently. Physical-device duplex is not yet verified." else "Recorded voice fallback · up to 30 seconds per utterance. Recorded fallback is selected in Details. Capture and playback run independently.", style = MaterialTheme.typography.bodySmall)
                if (state.recording || state.continuousListening) TextButton(onClick = { state.cancelInput() }) { Text(label("Stop listening")) }
                if (state.partial.isNotEmpty()) Text(state.partial)
                TextButton(onClick = { state.pauseSpeech() }) { Text(label("Pause speech")) }
                TextButton(onClick = state::stopOutput) { Text(label("Stop output")) }
                TextButton(onClick = state::resumeSpeech) { Text(label("Resume speech")) }
                OutlinedTextField(value = state.draft, onValueChange = { if (it.codePointCount(0, it.length) <= 8000) state.draft = it }, label = { Text(label("Ask about this")) }, modifier = Modifier.fillMaxWidth())
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    TextButton(onClick = { state.run { state.submit(explicit = "assist") } }, enabled = !state.busy) { Text(label("Send")) }
                    TextButton(onClick = { state.run { state.submit(explicit = "read") } }, enabled = !state.busy && state.selected.isNotEmpty()) { Text(label("Read")) }
                    TextButton(onClick = { state.run { state.submit(explicit = "explain") } }, enabled = !state.busy && state.selected.isNotEmpty()) { Text(label("Explain")) }
                }
                FlowRow {
                    TextButton(onClick = { state.run { state.submit(explicit = "translate") } }, enabled = !state.busy) { Text(label("Translate")) }
                    TextButton(onClick = { state.run { state.submit(explicit = "follow_up") } }, enabled = !state.busy && state.turns.any { it.optString("status") == "completed" }) { Text(label("Follow up")) }
                }
                state.contexts.forEachIndexed { index, source ->
                    val id = source.getString("id")
                    Row(Modifier.fillMaxWidth()) {
                        Checkbox(checked = id in state.selected, onCheckedChange = { checked ->
                            state.select(id, checked)
                        })
                        Column { Text("${label("Source contents")} ${index + 1}"); if (details) Text("${source.optString("state")} · ${source.optString("coverage")}", style = MaterialTheme.typography.bodySmall)
                            TextButton(onClick = { state.run { state.preview(source) } }) { Text(label("View source")) }
                            if (source.getJSONObject("source").optString("kind") == "video") TextButton(onClick = { state.run { state.originalVideo(source) } }) { Text(label("Play original video")) }
                        }
                    }
                }
                state.previewVideo?.let { file ->
                    val video = remember(file) { android.widget.VideoView(context) }
                    androidx.compose.ui.viewinterop.AndroidView(factory = { video.apply { setVideoPath(file.absolutePath); setMediaController(android.widget.MediaController(context)) } }, modifier = Modifier.fillMaxWidth().height(240.dp))
                    DisposableEffect(file) { onDispose { video.stopPlayback() } }
                }
                state.previewBytes?.let { bytes ->
                    val bitmap = remember(bytes) { android.graphics.BitmapFactory.decodeByteArray(bytes, 0, bytes.size) }
                    if (bitmap != null) {
                        DisposableEffect(bitmap) { onDispose { bitmap.recycle() } }
                        androidx.compose.foundation.Image(bitmap = bitmap.asImageBitmap(), contentDescription = "Attached source image", modifier = Modifier.fillMaxWidth().heightIn(max = 420.dp))
                    } else { Text(bytes.toString(Charsets.UTF_8), modifier = Modifier.fillMaxWidth()) }
                    state.previewSource?.takeIf { it.getJSONObject("source").optString("kind") == "document" }?.let { source ->
                        Row {
                            TextButton(onClick = { state.run { state.preview(source, state.previewPage - 1) } }, enabled = state.previewPage > 1 && !state.busy) { Text("Previous page") }
                            Text("Page ${state.previewPage} / ${source.optInt("pageCount", 1)}")
                            TextButton(onClick = { state.run { state.preview(source, state.previewPage + 1) } }, enabled = state.previewPage < source.optInt("pageCount", 1) && !state.busy) { Text("Next page") }
                        }
                    }
                    TextButton(onClick = { state.previewBytes = null; state.previewSource = null }) { Text("Close source") }
                }
                state.turns.forEach { turn ->
                    HorizontalDivider()
                    if (details) Text(turn.optString("status"), style = MaterialTheme.typography.labelLarge)
                    Text(label(if (turn.getString("track") == state.ownTrack) "Your words" else "Incoming words"), style = MaterialTheme.typography.titleSmall)
                    turn.optJSONObject("result")?.let { result ->
                        Text("Source contents", style = MaterialTheme.typography.titleSmall)
                        SelectionText(result.optString("sourceText"))
                        turn.optJSONArray("corrections")?.let { corrections ->
                            for (index in 0 until corrections.length()) {
                                val correction = corrections.getJSONObject(index)
                                Text("Human correction", style = MaterialTheme.typography.labelMedium)
                                SelectionText(correction.getString("text"))
                                if (correction.optString("note").isNotBlank()) Text(correction.getString("note"))
                            }
                        }
                        Text(label(result.optString("resolvedOperation", "Response").replaceFirstChar { it.uppercase() }), style = MaterialTheme.typography.titleSmall)
                        CompositionLocalProvider(LocalLayoutDirection provides if (result.optString("language") == "ar") LayoutDirection.Rtl else LayoutDirection.Ltr) { SelectionText(result.optString("text")) }
                        if (result.optString("uncertainty") != "none_reported") Text(label("Check the source."))
                        val evidence = result.optJSONArray("evidence")
                        if (details && evidence != null) for (i in 0 until evidence.length()) { val e = evidence.getJSONObject(i); Text("Source ${e.optString("contextId")}${if (e.has("frameAtMs")) " · ${e.optLong("frameAtMs")} ms" else ""}${if (e.has("quote")) ": ${e.optString("quote")}" else ""}", style = MaterialTheme.typography.bodySmall) }
                        val speech = result.optJSONObject("speech")
                        if (speech?.optString("state") == "ready" && state.canListen(turn)) TextButton(onClick = { state.listen(turn) }) { Text(label("Listen")) }
                        else if (details) Text("Voice: ${speech?.optString("state") ?: "unavailable"} ${speech?.optString("reason").orEmpty()}", style = MaterialTheme.typography.bodySmall)
                    }
                    turn.optJSONObject("error")?.let { Text(interpretNotice(state.language, "${it.optString("code")}: ${it.optString("message")}", details)) }
                }
                FlowRow {
                    TextButton(onClick = { state.run { state.connectLive() } }, enabled = !state.busy && state.ready("stt")) { Text("Reconnect voice") }
                    TextButton(onClick = { state.run { state.connectLive(takeOver = true) } }, enabled = !state.busy && state.ready("stt")) { Text("Move voice here") }
                    TextButton(onClick = { joinMenu = true }) { Text("Join") }
                    TextButton(onClick = { inviteMenu = true }) { Text("Invite") }
                }
                if (state.session?.optBoolean("demoUnreviewed") == true || state.capabilities?.optJSONObject("usage")?.optString("grantLabel") == "internal-demo-unreviewed-2026-12") Text("Unreviewed demo")
                state.session?.takeIf { state.canDelete && it.optString("mode") == "two_person" && it.optString("agencyId").isNotBlank() }?.let { session ->
                    TextButton(onClick = { guestMenu = true }) { Text("Invite a guest") }
                    if (guestMenu) com.allternit.feature.shell.interpret.setup.GuestInvitePanel(state.api, session.getString("id")) { guestMenu = false }
                }
                state.invitation?.let { invitation ->
                    Text("Invitation expires ${invitation.optString("expiresAt")}. The owner pays both tracks.")
                    SelectionText("${invitation.getString("inviteId")}\n${invitation.getString("secret")}")
                }
                FlowRow {
                    TextButton(onClick = { state.run { state.refresh() } }, enabled = !state.busy) { Text(label("Refresh")) }
                    TextButton(onClick = { state.run { state.recover() } }, enabled = !state.busy) { Text(label("Recover request")) }
                    if (state.canDelete && state.session != null) TextButton(onClick = { mutation = "delete" }) { Text(label("Delete conversation")) }
                    if (state.canLeave) TextButton(onClick = { mutation = "leave" }) { Text(label("Leave conversation")) }
                    if (state.canDelete) state.participantIds.forEach { id -> TextButton(onClick = { mutation = id }) { Text(label("Remove participant")) } }
                    if (details) TextButton(onClick = { state.run { state.recoverRemoval() } }) { Text(label("Retry removal")) }
                    TextButton(onClick = { state.newConversation() }) { Text(label("New conversation")) }
                }
                if (state.busy) TextButton(onClick = { state.background() }) { Text("Cancel wait") }
                Text("Sources are kept with this conversation until their expiry. Media can contain mistakes or instructions; Interpret does not execute actions.", style = MaterialTheme.typography.bodySmall)
            }
        }
    }
    mutation?.let { action -> AlertDialog(onDismissRequest = { mutation = null }, title = { Text(label(if (action == "delete") "Delete conversation" else if (action == "leave") "Leave conversation" else "Remove participant")) }, text = { Text(label("Access will be revoked. This cannot be undone.")) },
        confirmButton = { TextButton(onClick = { mutation = null; state.run { when(action) { "delete" -> state.deleteSession(); "leave" -> state.leaveSession(); else -> state.removeParticipant(action) } } }) { Text(label("Confirm")) } },
        dismissButton = { TextButton(onClick = { mutation = null }) { Text(label("Cancel")) } }) }
    if (joinMenu) AlertDialog(onDismissRequest = { joinMenu = false }, title = { Text("Join a conversation") }, text = {
        Column { Text("Use a separate device with a headset. The owner pays for both tracks.")
            OutlinedTextField(joinId, { joinId = it }, label = { Text("Invitation ID") })
            OutlinedTextField(joinSecret, { joinSecret = it }, label = { Text("Invitation secret") }) }
    }, confirmButton = { TextButton(onClick = { joinMenu = false; state.run { state.join(joinId.trim(), joinSecret.trim()); joinSecret = "" } }) { Text("Join") } })
    if (inviteMenu) AlertDialog(onDismissRequest = { inviteMenu = false }, title = { Text("Invite another person") }, text = {
        Column { Text("You pay for both tracks. This starts a new two-person conversation. Each person needs a separate device and headset. Choose their language.")
            interpretLanguages.forEach { (code, label) -> TextButton(onClick = { otherLanguage = code }) { Text(if (otherLanguage == code) "✓ $label" else label) } }
        }
    }, confirmButton = { TextButton(onClick = { inviteMenu = false; state.run { state.createTwoPerson(otherLanguage) } }) { Text("Create invitation") } })
    if (languageMenu) AlertDialog(onDismissRequest = { languageMenu = false }, title = { Text(label("Your language")) }, text = {
        Column { interpretLanguages.forEach { (code, label) -> TextButton(onClick = { state.chooseLanguage(code); languageMenu = false }) { Text(label) } } }
    }, confirmButton = {})
    if (showText) AlertDialog(onDismissRequest = { showText = false; selectedText = "" }, title = { Text("Text to read or translate") }, text = {
        OutlinedTextField(value = selectedText, onValueChange = { selectedText = it }, modifier = Modifier.fillMaxWidth(), label = { Text("Selected text") })
    }, confirmButton = { TextButton(onClick = { val value = selectedText; state.run { state.attachText(value) }; selectedText = ""; showText = false }, enabled = selectedText.trim().isNotEmpty() && selectedText.toByteArray(Charsets.UTF_8).size <= 8000) { Text("Attach text") } }, dismissButton = { TextButton(onClick = { selectedText = ""; showText = false }) { Text("Cancel") } })
    if (sourceMenu) AlertDialog(onDismissRequest = { sourceMenu = false }, title = { Text(label("Show something")) }, text = {
        Column {
            TextButton(onClick = { sourceMenu = false; if (context.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) launchCamera() else { cameraPermissionPin = state.generation; cameraPermission.launch(Manifest.permission.CAMERA) } }) { Text(label("Camera")) }
            TextButton(onClick = { sourceMenu = false; pickerPin = state.navigationGeneration; picker.launch(arrayOf("image/*", "video/mp4", "video/webm")) }) { Text(label("Photos or video")) }
            TextButton(onClick = { sourceMenu = false; pickerPin = state.navigationGeneration; picker.launch(arrayOf("image/*", "video/mp4", "video/webm", "application/pdf", "text/plain")) }) { Text(label("Document or screenshot")) }
            Text("PDF is not supported. Choose a photo or screenshot of a document.")
        }
    }, confirmButton = {})
}
@Composable private fun SelectionText(text: String) { androidx.compose.foundation.text.selection.SelectionContainer { Text(text) } }

/** First-run and Device check cover the whole screen; back or the screen's own controls leave them. */
@Composable
private fun InterpretSetupHost(state: InterpretState) {
    when (state.setup) {
        InterpretSetupMode.FirstRun -> com.allternit.feature.shell.interpret.setup.FirstRun(state.language, onDone = state::finishFirstRun, onCancel = { state.setup = null })
        InterpretSetupMode.DeviceCheck -> {
            BackHandler { state.setup = null }
            Column(Modifier.fillMaxSize().background(AllternitTheme.colors.bgPrimary).statusBarsPadding().navigationBarsPadding().verticalScroll(rememberScrollState()).padding(20.dp)) {
                com.allternit.feature.shell.interpret.setup.DeviceCheck(state.language, onDone = state::finishDeviceCheck, onClose = { state.setup = null })
            }
        }
        null -> Unit
    }
}
