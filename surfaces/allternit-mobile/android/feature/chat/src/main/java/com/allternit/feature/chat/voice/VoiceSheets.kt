package com.allternit.feature.chat.voice

import android.Manifest
import android.content.Context
import android.os.Build
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.spring
import androidx.compose.runtime.snapshotFlow
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.util.lerp
import kotlinx.coroutines.launch
import kotlin.math.abs
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.allternit.core.design.AllternitStatic
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.unit.sp
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import com.allternit.core.design.AllternitRadii
import com.allternit.core.design.AllternitSerif
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR
import kotlinx.coroutines.delay

/** iOS AppPermission: what the priming sheet explains before the system dialog. Shown once per install. */
enum class AppPermission(val icon: Int, val title: String, val message: String) {
    Photos(com.allternit.core.design.R.drawable.ph_image, "Access your photos?", "Pick photos to attach to your chat, and see recent ones right in the composer."),
    Camera(com.allternit.core.design.R.drawable.ph_camera, "Use your camera?", "Take a photo and attach it straight to your chat."),
    Microphone(com.allternit.core.design.R.drawable.ph_microphone, "Dictate messages?", "Allternit transcribes what you say into the message field. Audio is only used while you dictate."),
    Notifications(com.allternit.core.design.R.drawable.ph_bell, "Let your bots reach you?", "Know when a task finishes or a bot needs your approval. No marketing messages. Change this in Settings.");

    private val key: String get() = "allternit-priming-shown-${name.lowercase()}"
    fun hasPrimed(context: Context): Boolean = prefs(context).getBoolean(key, false)
    fun markPrimed(context: Context) { prefs(context).edit().putBoolean(key, true).apply() }

    /** The Android runtime permission behind it; null when Android shows no dialog (the photo picker). */
    val manifestPermission: String?
        get() = when (this) {
            Photos -> null
            Camera -> Manifest.permission.CAMERA
            Microphone -> Manifest.permission.RECORD_AUDIO
            Notifications -> if (Build.VERSION.SDK_INT >= 33) Manifest.permission.POST_NOTIFICATIONS else null
        }

    fun isGranted(context: Context): Boolean = manifestPermission?.let { context.checkSelfPermission(it) == android.content.pm.PackageManager.PERMISSION_GRANTED } ?: true

    companion object {
        private fun prefs(context: Context) = context.getSharedPreferences("allternit_priming", Context.MODE_PRIVATE)
        fun resetAll(context: Context) { prefs(context).edit().clear().apply() }
    }
}

/**
 * The iOS flow around a system permission: when the dialog is still pending and the app hasn't primed
 * yet, show [PermissionPrimingSheet] first; Continue opens the system dialog. [then] runs with the result.
 * Call the returned function to start it.
 */
@Composable
fun rememberPrimedPermission(permission: AppPermission, then: (granted: Boolean) -> Unit): () -> Unit {
    val context = LocalContext.current
    var priming by remember { mutableStateOf(false) }
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted -> then(granted) }
    if (priming) {
        PermissionPrimingSheet(permission, onDismiss = { priming = false }) {
            priming = false
            permission.manifestPermission?.let { launcher.launch(it) } ?: then(true)
        }
    }
    return {
        when {
            permission.isGranted(context) -> then(true)
            !permission.hasPrimed(context) -> priming = true
            else -> permission.manifestPermission?.let { launcher.launch(it) } ?: then(true)
        }
    }
}

/** iOS PermissionPrimingSheet: the notifications layout (example rows) or the standard one (icon, copy, Continue / Not Now). */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun PermissionPrimingSheet(permission: AppPermission, onDismiss: () -> Unit, onContinue: () -> Unit) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val state = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = state, containerColor = c.bgPrimary) {
        Column(
            Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 24.dp).padding(bottom = 16.dp).testTag("permissionPriming-${permission.name.lowercase()}"),
            horizontalAlignment = if (permission == AppPermission.Notifications) Alignment.Start else Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            if (permission == AppPermission.Notifications) {
                ExampleRow(Color(0xFFDBE8F7), "Research finished", "Sources gathered, ready to read")
                ExampleRow(Color(0xFFE0EDD1), "Code task done", "Changes ready for review")
                ExampleRow(Color(0xFFF5DBDB), "A bot needs your approval", "It waits until you answer")
                Spacer(Modifier.height(8.dp))
            } else {
                Box(Modifier.size(64.dp).clip(RoundedCornerShape(AllternitRadii.LG)).background(c.accentPrimary.copy(alpha = 0.12f))
                    .border(1.dp, c.accentPrimary.copy(alpha = 0.28f), RoundedCornerShape(AllternitRadii.LG)), contentAlignment = Alignment.Center) {
                    Icon(painterResource(permission.icon), null, tint = c.accentPrimary, modifier = Modifier.size(28.dp))
                }
            }
            Text(permission.title, color = c.textPrimary, fontSize = 22.sp, fontWeight = FontWeight.SemiBold,
                textAlign = if (permission == AppPermission.Notifications) TextAlign.Start else TextAlign.Center)
            Text(permission.message, color = c.textSecondary, fontSize = 15.sp, lineHeight = 21.sp,
                textAlign = if (permission == AppPermission.Notifications) TextAlign.Start else TextAlign.Center)
            Spacer(Modifier.height(8.dp))
            PrimaryButton(if (permission == AppPermission.Notifications) "Turn on notifications" else "Continue", "permissionPrimingContinue") {
                permission.markPrimed(context)
                onContinue()
            }
            Text(
                if (permission == AppPermission.Notifications) "Not now" else "Not Now",
                color = c.textSecondary, fontSize = 16.sp, textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth().clip(CircleShape).clickable { permission.markPrimed(context); onDismiss() }.padding(vertical = 12.dp).testTag("permissionPrimingNotNow"),
            )
        }
    }
}

@Composable
private fun ExampleRow(tint: Color, title: String, detail: String) {
    Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(Color.White).border(1.dp, Color.Black.copy(alpha = 0.06f), RoundedCornerShape(14.dp)).padding(12.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Box(Modifier.size(32.dp).clip(RoundedCornerShape(8.dp)).background(tint), contentAlignment = Alignment.Center) {
            Icon(painterResource(com.allternit.core.design.R.drawable.ph_bell), null, tint = Color.Black.copy(alpha = 0.6f), modifier = Modifier.size(16.dp))
        }
        Column {
            Text(title, color = Color.Black.copy(alpha = 0.88f), fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
            Text(detail, color = Color.Black.copy(alpha = 0.55f), fontSize = 12.5.sp)
        }
    }
}

@Composable
private fun PrimaryButton(label: String, tag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Box(Modifier.fillMaxWidth().height(50.dp).clip(RoundedCornerShape(AllternitRadii.MD)).background(c.accentPrimary).clickable(onClick = onClick).testTag(tag),
        contentAlignment = Alignment.Center) { Text(label, color = c.onAccent, fontSize = 16.sp, fontWeight = FontWeight.SemiBold) }
}

/** iOS DictationOnboardingSheet: shown before the first dictation; the speech language list; Continue. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun DictationOnboardingSheet(onDismiss: () -> Unit, onContinue: () -> Unit) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    LaunchedEffect(Unit) { VoicePrefs.load(context) }
    var expanded by remember { mutableStateOf(false) }
    ModalBottomSheet(onDismissRequest = onDismiss, containerColor = c.bgPrimary) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().padding(horizontal = 24.dp).padding(bottom = 16.dp).testTag("dictationOnboarding")) {
            Column(Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(20.dp)) {
                Box(Modifier.size(64.dp).clip(CircleShape).background(c.accentPrimary.copy(alpha = 0.12f)).border(1.dp, c.accentPrimary.copy(alpha = 0.28f), CircleShape), contentAlignment = Alignment.Center) {
                    Icon(painterResource(com.allternit.core.design.R.drawable.ph_microphone), null, tint = c.accentPrimary, modifier = Modifier.size(28.dp))
                }
                Text("Send messages to Allternit using your voice.", color = c.textPrimary, fontSize = 22.sp, fontWeight = FontWeight.SemiBold, textAlign = TextAlign.Center)
                Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(14.dp)) {
                    Bullet(DesignR.drawable.ph_globe, "Choose a language to speak in")
                    Bullet(com.allternit.core.design.R.drawable.ph_clock, "Dictate for up to 10 minutes")
                    Bullet(com.allternit.core.design.R.drawable.ph_chat_circle, "Chat more quickly and naturally")
                }
                Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(AllternitRadii.MD)).border(1.dp, c.borderSubtle, RoundedCornerShape(AllternitRadii.MD))) {
                    Row(Modifier.fillMaxWidth().clickable { expanded = !expanded }.padding(14.dp).testTag("dictationLanguage"), verticalAlignment = Alignment.CenterVertically) {
                        Text("Speech language", color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f))
                        Text(VoicePrefs.speechLanguage?.label ?: "System default", color = c.textSecondary, fontSize = 15.sp)
                    }
                    if (expanded) {
                        LanguageOption("System default", VoicePrefs.speechLanguage == null) { VoicePrefs.setLanguage(context, null); expanded = false }
                        SpeechLanguage.available.forEach { l ->
                            LanguageOption(l.label, VoicePrefs.speechLanguage == l) { VoicePrefs.setLanguage(context, l); expanded = false }
                        }
                    }
                }
            }
            Spacer(Modifier.height(16.dp))
            PrimaryButton("Continue", "dictationOnboardingContinue") {
                markDictationOnboardingShown(context)
                onContinue()
            }
        }
    }
}

/**
 * "Download over mobile data?", asked once for each language pack. Dismissing it means "wait". Either answer gets the
 * download going: now, or on the next Wi-Fi. Until it is done the recognizer in use stays.
 */
@Composable
fun SpeechMobileDataDialog(onDone: () -> Unit) {
    val context = LocalContext.current
    val pack = TinyAsrPacks.current() ?: return
    val answer = { allow: Boolean -> VoicePrefs.setSpeechOnMobileData(context, pack.id, allow); TinyAsrPacks.prepare(context); onDone() }
    androidx.compose.material3.AlertDialog(
        onDismissRequest = { answer(false) },
        title = { Text("Download ${TinyAsr.currentName()} speech?") },
        text = { Text("It's a ${VoicePackManager.megabytes(pack.totalBytes)} download, one time. You're on mobile data or a metered network.") },
        confirmButton = { androidx.compose.material3.TextButton(onClick = { answer(true) }, modifier = Modifier.testTag("speechMobileDataAllow")) { Text("Download now") } },
        dismissButton = { androidx.compose.material3.TextButton(onClick = { answer(false) }, modifier = Modifier.testTag("speechMobileDataWait")) { Text("Wait for Wi-Fi") } },
    )
}

fun dictationOnboardingShown(context: Context): Boolean =
    context.getSharedPreferences("allternit_priming", Context.MODE_PRIVATE).getBoolean("allternit-dictation-onboarding-shown", false)

fun markDictationOnboardingShown(context: Context) {
    context.getSharedPreferences("allternit_priming", Context.MODE_PRIVATE).edit().putBoolean("allternit-dictation-onboarding-shown", true).apply()
}

@Composable
private fun Bullet(icon: Int, text: String) {
    val c = AllternitTheme.colors
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Icon(painterResource(icon), null, tint = c.textSecondary, modifier = Modifier.size(18.dp))
        Text(text, color = c.textPrimary, fontSize = 15.sp)
    }
}

@Composable
private fun LanguageOption(label: String, selected: Boolean, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Row(Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 14.dp, vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
        Text(label, color = c.textPrimary, fontSize = 15.sp, modifier = Modifier.weight(1f))
        if (selected) Icon(painterResource(DesignR.drawable.ph_check), null, tint = c.accentPrimary, modifier = Modifier.size(16.dp))
    }
}

/**
 * iOS VoiceSettingsSheet: the live mode look (the bot's own first when voice mode is with a bot, then the defaults),
 * then the Voice carousel, language, speed and mode.
 *
 * The carousel lists the phone's voices by readable name ([phoneVoiceOptions]). When the on-phone Kokoro voice reads
 * the replies ([kokoro]: the "On this device" engine with the Kokoro pack installed), the phone's voices don't speak,
 * so the carousel lists Kokoro's voices instead, the same pick as Settings › Voice › Reply voice, and says when the
 * bot answers in its own voice. iOS's sheet always lists the system voices; this keeps the sheet true to what speaks.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun VoiceSettingsSheet(speaker: Speaker, bot: VoiceBot? = null, kokoro: Boolean = false, onDismiss: () -> Unit) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    var voices by remember { mutableStateOf<List<PhoneVoice>>(emptyList()) }
    LaunchedEffect(VoicePrefs.speechLanguage, kokoro) {
        if (kokoro) return@LaunchedEffect
        // TextToSpeech binds asynchronously; retry briefly until it reports its voices.
        repeat(20) {
            voices = speaker.voices()
            if (voices.isNotEmpty()) return@LaunchedEffect
            delay(250)
        }
    }
    ModalBottomSheet(onDismissRequest = onDismiss, containerColor = c.bgPrimary) {
        Column(Modifier.fillMaxWidth().navigationBarsPadding().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp).padding(bottom = 20.dp).testTag("voiceSettingsSheet"),
            verticalArrangement = Arrangement.spacedBy(24.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("Voice settings", color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
                Text("Done", color = c.accentPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.clickable(onClick = onDismiss).padding(8.dp).testTag("voiceSettingsDone"))
            }
            if (bot != null) LiveModeLookSection(bot = bot)
            LiveModeLookSection()
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text("Voice", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                if (kokoro) {
                    val own = bot?.voiceId?.takeIf { it in KokoroVoices.all }
                    Text(
                        if (bot != null && own != null) "${bot.name} answers in its own voice, ${KokoroVoices.label(own)}. This voice is for chats without their own."
                        else "Replies use Kokoro, a natural voice that runs on this phone.",
                        color = c.textSecondary, fontSize = 12.sp,
                    )
                    val picked = KokoroVoices.resolve(null, VoicePrefs.kokoroVoice)
                    // No sample here: Kokoro speaks through its own engine, which the sheet has no handle on.
                    VoiceCardPager(
                        count = KokoroVoices.all.size,
                        selectedIndex = KokoroVoices.all.indexOf(picked).coerceAtLeast(0),
                        onPick = { i -> VoicePrefs.setKokoroVoice(context, KokoroVoices.all[i]) },
                    ) { i, selected ->
                        val id = KokoroVoices.all[i]
                        VoiceCard(
                            name = id.substringAfterLast('_').replaceFirstChar { it.uppercase() },
                            detail = "${if (id.startsWith("b")) "British" else "American"} · Kokoro",
                            selected = selected, tag = "voiceKokoroCard-$id",
                        )
                    }
                    Text("A new pick speaks from your next voice chat.", color = c.textSecondary, fontSize = 11.sp)
                } else if (voices.isEmpty()) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 2.dp, color = c.textSecondary)
                        Text("Loading voices…", color = c.textSecondary, fontSize = 13.sp)
                    }
                } else {
                    val current = voices.indexOfFirst { VoicePrefs.voiceIdentifier == it.id }.let { if (it < 0) 0 else it }
                    VoiceCardPager(
                        count = voices.size, selectedIndex = current,
                        onPick = { i ->
                            VoicePrefs.setVoice(context, voices[i].id)
                            // Picking plays a sample in that voice.
                            speaker.stop()
                            speaker.speakChunk("Hi, this is ${voices[i].name}.")
                        },
                    ) { i, selected -> VoiceCard(voices[i].name, voices[i].detail, selected, "voiceCard-$i") }
                }
            }
            ChoiceRow("Language", "Speech recognition and playback language",
                listOf<Pair<String, () -> Unit>>("System default" to { VoicePrefs.setLanguage(context, null) }) + SpeechLanguage.available.map { l -> l.label to { VoicePrefs.setLanguage(context, l) } },
                VoicePrefs.speechLanguage?.label ?: "System default")
            ChoiceRow("Speed", "Voice playback speed",
                VoicePrefs.speechSpeeds.map { s -> speedLabel(s) to { VoicePrefs.setSpeed(context, s) } }, speedLabel(VoicePrefs.speechSpeed))
            ChoiceRow("Mode", "Hands free listens after each reply; push to talk records while you hold the mic",
                VoiceInteractionMode.entries.map { m -> m.label to { VoicePrefs.setMode(context, m) } }, VoicePrefs.interactionMode.label)
        }
    }
}

/**
 * Voice cards that snap one at a time (4.3): the centred card is large and lit, its neighbours small and dim, page
 * dots below. Settling on a card picks it ([onPick]); tapping a neighbour moves to it. Reduce motion: no scale or
 * glow change, and taps jump instead of gliding.
 */
@Composable
private fun VoiceCardPager(count: Int, selectedIndex: Int, onPick: (Int) -> Unit, card: @Composable (Int, Boolean) -> Unit) {
    val c = AllternitTheme.colors
    val reduce = rememberReduceMotion()
    val scope = rememberCoroutineScope()
    val pager = rememberPagerState(initialPage = selectedIndex.coerceIn(0, (count - 1).coerceAtLeast(0))) { count }
    val glowKick = remember { Animatable(0f) }
    // The first settled page is the saved pick, not a new one.
    var started by remember { mutableStateOf(false) }
    LaunchedEffect(pager) {
        snapshotFlow { pager.settledPage }.collect { page ->
            if (started) {
                if (page != selectedIndex) onPick(page)
                if (!reduce) { glowKick.snapTo(1f); glowKick.animateTo(0f, spring(dampingRatio = 0.7f, stiffness = 120f)) }
            }
            started = true
        }
    }
    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(10.dp)) {
        BoxWithConstraints(Modifier.fillMaxWidth()) {
            val cardW = 120.dp
            val side = ((maxWidth - cardW) / 2).coerceAtLeast(0.dp)
            HorizontalPager(
                state = pager, contentPadding = PaddingValues(horizontal = side), pageSpacing = 14.dp,
                modifier = Modifier.fillMaxWidth().height(170.dp).testTag("voiceCardPager"),
                verticalAlignment = Alignment.CenterVertically,
            ) { page ->
                val near = 1f - minOf(1f, abs(pager.currentPage - page + pager.currentPageOffsetFraction))
                Box(
                    Modifier.width(cardW).height(cardW).graphicsLayer {
                        val k = if (reduce) 1f else lerp(0.84f, 1.12f, near)
                        scaleX = k; scaleY = k
                        alpha = lerp(0.55f, 1f, near)
                    }.clickable(interactionSource = remember { androidx.compose.foundation.interaction.MutableInteractionSource() }, indication = null) {
                        if (page != pager.currentPage) scope.launch { if (reduce) pager.scrollToPage(page) else pager.animateScrollToPage(page) }
                    },
                    contentAlignment = Alignment.Center,
                ) {
                    // Soft glow under the lit card; it swells when a new one settles.
                    Box(Modifier.matchParentSize().graphicsLayer {
                        alpha = near * (0.5f + 0.4f * glowKick.value)
                        translationY = 18.dp.toPx()
                    }.background(Brush.radialGradient(listOf(c.accentPrimary.copy(alpha = 0.45f), Color.Transparent))))
                    card(page, page == pager.currentPage)
                }
            }
        }
        if (count > 1) Row(horizontalArrangement = Arrangement.spacedBy(6.dp), modifier = Modifier.semantics(mergeDescendants = true) { contentDescription = "Voice ${pager.currentPage + 1} of $count" }) {
            repeat(count) { i ->
                Box(Modifier.size(if (i == pager.currentPage) 7.dp else 5.dp).clip(CircleShape).background(if (i == pager.currentPage) c.accentPrimary else c.textPrimary.copy(alpha = 0.2f)))
            }
        }
    }
}

/** iOS voiceCard: a 120 pt card, the waveform (accent when picked), the name in serif and a caption. */
@Composable
private fun VoiceCard(name: String, detail: String, selected: Boolean, tag: String) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(AllternitRadii.MD)
    Column(
        Modifier.width(120.dp).height(120.dp).clip(shape).background(c.bgSecondary)
            // iOS: AccentPrimary at 2 when picked, else Theme.borderWarmDefault (TextPrimary at 11%).
            .border(if (selected) 2.dp else 1.dp, if (selected) c.accentPrimary else c.textPrimary.copy(alpha = 0.11f), shape)
            .semantics { contentDescription = "$name, $detail"; this.selected = selected }
            .padding(12.dp).testTag(tag),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(painterResource(com.allternit.core.design.R.drawable.ph_waveform), null, tint = if (selected) c.accentPrimary else c.textSecondary, modifier = Modifier.size(16.dp))
        Spacer(Modifier.weight(1f))
        Text(name, color = c.textPrimary, fontSize = 15.sp, lineHeight = 18.sp, fontWeight = FontWeight.SemiBold, fontFamily = AllternitSerif, maxLines = 2, overflow = TextOverflow.Ellipsis)
        Text(detail, color = c.textSecondary, fontSize = 11.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

private fun speedLabel(s: Float): String = if (s == 1.0f) "1×" else "${s.toString().trimEnd('0').trimEnd('.')}×"

/** iOS settingsRow with a menu Picker; Android shows the choices as tappable chips (no menus as the main way). */
@Composable
private fun ChoiceRow(title: String, detail: String, options: List<Pair<String, () -> Unit>>, current: String) {
    val c = AllternitTheme.colors
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Column {
            Text(title, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
            Text(detail, color = c.textSecondary, fontSize = 12.sp)
        }
        Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            options.forEach { (label, pick) ->
                val on = label == current
                Text(label, color = if (on) c.onAccent else c.textPrimary, fontSize = 13.sp,
                    modifier = Modifier.clip(CircleShape).background(if (on) c.accentPrimary else c.fillNeutral).clickable { pick() }.padding(horizontal = 12.dp, vertical = 7.dp))
            }
        }
    }
}

// ── Allternit Live: the island, the call deck under the composer, ask and result cards ───────────
// Approved look (mockup/flow.jsx Phone): a black capsule centered at the top, the thread above, the live transcript
// in italics above the composer, tool lines "+ On it.", and a deck under the composer tinted blue while you talk and
// warm while the agent talks. Allternit tokens only: white plus fill-neutral, graphite in dark mode, no tan.

private val LiveBlue = Color(0xFFCFE3FB)
private val LiveWarm = Color(0xFFFBE1DC)

/** The black capsule (IslandPill look), horizontally centered by its caller's Box. [onClick] opens the details. */
@Composable
fun LiveIsland(run: LiveRunView, modifier: Modifier = Modifier, onClick: (() -> Unit)? = null) {
    val needs = run.needsYou.isNotEmpty()
    val label = run.islandLabel
    val reduce = rememberReduceMotion()
    val shape = RoundedCornerShape(if (needs) 20.dp else 18.dp)
    var m = modifier.clip(shape).background(Color.Black)
    if (onClick != null) m = m.clickable(role = Role.Button, onClickLabel = "Open the run", onClick = onClick)
    Column(
        m.padding(horizontal = 12.dp, vertical = if (needs) 10.dp else 6.dp).testTag("liveIsland")
            .semantics(mergeDescendants = true) { contentDescription = "Allternit Live, $label" },
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            when {
                run.state == "done" -> Icon(painterResource(DesignR.drawable.ph_check), null, tint = Color(0xFF4ADE80), modifier = Modifier.size(13.dp))
                run.isTerminal -> Icon(painterResource(DesignR.drawable.ph_x), null, tint = Color(0xFFF87171), modifier = Modifier.size(13.dp))
                run.voicePhase == "listening" && run.voiceSpeaker == "you" -> LiveWave(reduce)
                else -> CircularProgressIndicator(Modifier.size(12.dp), strokeWidth = 1.5.dp, color = Color.White.copy(alpha = 0.85f))
            }
            Text(label, color = Color.White, fontSize = 12.sp, fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        if (needs) Text(run.needsYou.first().title, color = Color.White.copy(alpha = 0.72f), fontSize = 11.sp, maxLines = 2, modifier = Modifier.padding(top = 2.dp))
    }
}

/** Four bars that breathe while you talk; still with reduce motion. */
@Composable
private fun LiveWave(reduce: Boolean) {
    val t = androidx.compose.animation.core.rememberInfiniteTransition(label = "liveWave")
    Row(Modifier.height(12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(2.dp)) {
        repeat(4) { i ->
            val h by t.animateFloat(
                0.4f, 1f,
                androidx.compose.animation.core.infiniteRepeatable(androidx.compose.animation.core.tween(500 + i * 90), androidx.compose.animation.core.RepeatMode.Reverse), label = "bar$i",
            )
            Box(Modifier.width(2.dp).height((12 * (if (reduce) 0.7f else h)).dp).clip(CircleShape).background(Color.White))
        }
    }
}

/** A needs-you ask: Approve, Edit, Not yet. A send or delete waits out its countdown unless you say Not yet. */
@Composable
fun LiveNeedsYouCard(item: LiveNeedsYou, onAnswer: (action: String) -> Unit, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    var now by remember { mutableStateOf(System.currentTimeMillis()) }
    val pauseMs = remember(item.pauseUntil) { item.pauseUntil?.let { runCatching { java.time.Instant.parse(it).toEpochMilli() }.getOrNull() } }
    LaunchedEffect(pauseMs) { while (pauseMs != null && now < pauseMs) { delay(500); now = System.currentTimeMillis() } }
    val secs = pauseMs?.let { ((it - now) / 1000).toInt() }?.takeIf { it > 0 }
    Column(
        modifier.fillMaxWidth().clip(RoundedCornerShape(16.dp)).background(c.fillNeutral).border(1.dp, c.borderSubtle, RoundedCornerShape(16.dp))
            .padding(12.dp).testTag("liveNeedsYou"),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Text(item.appName?.let { "$it needs you" } ?: "Needs you", color = c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
        Text(item.title, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium)
        item.detail?.let { Text(it, color = c.textSecondary, fontSize = 13.sp) }
        secs?.let { Text("Goes ahead in ${it}s unless you say Not yet.", color = c.textSecondary, fontSize = 12.sp, modifier = Modifier.testTag("liveCountdown")) }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if ("approve" in item.actions) LivePill(if (item.kind == "send") "Send" else "Approve", filled = true, tag = "liveApprove") { onAnswer("approve") }
            if ("edit" in item.actions) LivePill("Edit", filled = false, tag = "liveEdit") { onAnswer("edit") }
            if ("not_yet" in item.actions) LivePill("Not yet", filled = false, tag = "liveNotYet") { onAnswer("not_yet") }
        }
    }
}

@Composable
fun LivePill(label: String, filled: Boolean, tag: String, enabled: Boolean = true, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Box(
        Modifier.height(36.dp).clip(CircleShape).background(if (filled) c.textPrimary else c.fillNeutral)
            .clickable(enabled = enabled, role = Role.Button, onClickLabel = label, onClick = onClick).padding(horizontal = 16.dp).testTag(tag),
        contentAlignment = Alignment.Center,
    ) { Text(label, color = if (filled) c.bgPrimary else c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold) }
}

/** A result card in the thread ("Loop venue held"): app, status, title, value and a few rows. Send never skips approval. */
@Composable
fun LiveResultCard(result: LiveResult, onAction: (action: String) -> Unit, modifier: Modifier = Modifier) {
    val c = AllternitTheme.colors
    val status = when (result.status) { "held" -> "Held"; "waiting" -> "Ready to send"; "sent" -> "Sent"; "failed" -> "Failed"; else -> "Done" }
    val tone = when (result.status) { "failed" -> AllternitStatic.StatusError; "waiting" -> AllternitStatic.StatusWarning; else -> AllternitStatic.StatusSuccess }
    Column(
        modifier.fillMaxWidth().clip(RoundedCornerShape(14.dp)).background(c.bgPrimary).border(1.dp, c.borderSubtle, RoundedCornerShape(14.dp))
            .padding(12.dp).testTag("liveResultCard"),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            Box(Modifier.size(7.dp).clip(CircleShape).background(tone))
            Text(listOfNotNull(result.appName, status).joinToString(" · "), color = c.textSecondary, fontSize = 12.sp, modifier = Modifier.weight(1f))
            result.value?.let { Text(it, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold) }
        }
        Text(result.title, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium)
        result.detail?.let { Text(it, color = c.textSecondary, fontSize = 13.sp, maxLines = 3, overflow = TextOverflow.Ellipsis) }
        result.rows.take(4).forEach { (k, v) ->
            Row(Modifier.fillMaxWidth()) {
                Text(k, color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.weight(1f))
                Text(v, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium)
            }
        }
        if (result.actions.isNotEmpty()) Row(Modifier.padding(top = 4.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if ("send" in result.actions) LivePill("Send", filled = true, tag = "liveResultSend") { onAction("send") }
            if ("edit" in result.actions) LivePill("Edit", filled = false, tag = "liveResultEdit") { onAction("edit") }
            if ("open" in result.actions) LivePill("Open", filled = false, tag = "liveResultOpen") { onAction("open") }
        }
    }
}

/**
 * The call view while a run works: result cards and tool lines over an italic live transcript, then the deck. The
 * tint eases to blue while you talk and warm while the agent talks or works (it snaps with reduce motion). Mic,
 * Stop for the whole run, open full-screen, and end the call.
 */
@Composable
fun LiveVoiceDeck(host: VoiceHost, vm: VoiceModeViewModel, onEnd: (Int) -> Unit) {
    val c = AllternitTheme.colors
    val run = vm.liveRun ?: return
    val reduce = rememberReduceMotion()
    val youTalking = vm.state == TurnState.Listening
    val tint by androidx.compose.animation.animateColorAsState(
        if (youTalking) LiveBlue else LiveWarm, if (reduce) androidx.compose.animation.core.snap() else androidx.compose.animation.core.tween(600), label = "liveTint",
    )
    val dark = c.bgPrimary.luminance() < 0.5f
    val wash = tint.copy(alpha = if (dark) 0.16f else 0.55f)
    val shape = RoundedCornerShape(topStart = 22.dp, topEnd = 22.dp)
    Column(
        Modifier.fillMaxWidth().clip(shape).background(Brush.verticalGradient(listOf(c.bgPrimary, wash)))
            .padding(horizontal = 14.dp).padding(top = 10.dp, bottom = 8.dp).testTag("liveDeck"),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        run.needsYou.firstOrNull()?.let { item -> LiveNeedsYouCard(item, onAnswer = { vm.answerNeedsYou(item, it) }) }
        run.results.forEach { r -> LiveResultCard(r, onAction = { vm.resultAction(r, it) }) }
        vm.liveLines.takeLast(4).forEach { line ->
            if (line.you) Text(
                line.text, color = c.textPrimary, fontSize = 14.sp,
                modifier = Modifier.align(Alignment.End).clip(RoundedCornerShape(14.dp)).background(c.fillNeutral).padding(horizontal = 10.dp, vertical = 5.dp),
            ) else Text("+ ${line.text}", color = c.textSecondary, fontSize = 14.sp, maxLines = 2, overflow = TextOverflow.Ellipsis, modifier = Modifier.testTag("liveToolLine"))
        }
        if (youTalking && vm.liveTranscript.isNotEmpty()) Text(
            vm.liveTranscript, color = c.textPrimary.copy(alpha = 0.85f), fontSize = 16.sp, fontStyle = androidx.compose.ui.text.font.FontStyle.Italic,
            textAlign = TextAlign.Center, maxLines = 3, overflow = TextOverflow.Ellipsis, modifier = Modifier.fillMaxWidth().testTag("liveTranscript"),
        )
        vm.statusLine?.let { Text(it, color = AllternitStatic.StatusWarning, fontSize = 12.sp, textAlign = TextAlign.Center, modifier = Modifier.fillMaxWidth()) }
        Row(Modifier.fillMaxWidth().navigationBarsPadding(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            BarButton(
                if (vm.isMuted) DesignR.drawable.ph_microphone_slash else DesignR.drawable.ph_microphone_fill,
                if (vm.isMuted) "Unmute microphone" else "Mute microphone", "liveMute",
                tint = if (vm.isMuted) AllternitStatic.StatusError else null,
            ) { vm.toggleMute() }
            Text(
                when { run.isTerminal -> run.islandLabel; youTalking -> "Listening…"; else -> run.islandLabel },
                color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f),
            )
            if (!run.isTerminal) LivePill("Stop", filled = false, tag = "liveStop") { vm.stopRun() }
            BarButton(DesignR.drawable.ph_x, "End voice chat", "liveEnd") { host.end()?.let(onEnd) }
        }
    }
}
