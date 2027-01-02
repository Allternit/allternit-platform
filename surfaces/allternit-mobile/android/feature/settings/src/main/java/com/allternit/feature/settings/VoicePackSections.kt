package com.allternit.feature.settings

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.TextAutoSize
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.chat.voice.DeviceVoice
import com.allternit.feature.chat.voice.KokoroVoices
import com.allternit.feature.chat.voice.SpeechLanguage
import com.allternit.feature.chat.voice.SpeechMobileDataDialog
import com.allternit.feature.chat.voice.SpeechPackState
import com.allternit.feature.chat.voice.TinyAsr
import com.allternit.feature.chat.voice.TinyAsrPack
import com.allternit.feature.chat.voice.TinyAsrPacks
import com.allternit.feature.chat.voice.VoicePack
import com.allternit.feature.chat.voice.VoicePackManager
import com.allternit.feature.chat.voice.VoicePackState
import com.allternit.feature.chat.voice.VoicePrefs

/*
 * Settings › Voice › "Speech to text" and "Reply voice" (iOS SettingsPages voice page + ReplyVoiceSection): how the
 * on-phone engine listens, the Kokoro voice pack (download, progress, pause, resume, cancel, remove, space used) and
 * the voice bots use when they have none of their own.
 */

/** iOS "Speech to text" radio cards. */
@Composable
internal fun SpeechToTextSection(onPickLanguage: () -> Unit) {
    val context = LocalContext.current
    LaunchedEffect(Unit) { VoicePrefs.load(context) }
    SLabel("Speech to text")
    if (TinyAsr.enabled) {
        SNote("Turns what you say into text on this phone. Works offline after one download.")
        SpeechLanguageRow(onPickLanguage)
    } else SNote("How speech becomes text when voice runs on this device. Both stay on this device.")
    SCard {
        if (TinyAsr.enabled) listOf(
            Triple(VoicePrefs.LISTENING_AUTOMATIC, "Automatic (recommended)", "Allternit listens. Android's recognizer fills in while your language downloads."),
            Triple(VoicePrefs.LISTENING_ALLTERNIT, "Allternit on-device", "Only ever uses Allternit's recognizer. Waits for the download."),
        ).ListeningChoices()
        else listOf(
            Triple(VoicePrefs.LISTENING_AUTOMATIC, "Automatic (recommended)", "Uses Android's on-device speech recognition when this phone has it, otherwise Allternit's."),
            Triple(VoicePrefs.LISTENING_ALLTERNIT, "Allternit on-device", "Always uses Allternit's own recognizer (Moonshine, English)."),
        ).ListeningChoices()
    }
    if (TinyAsr.enabled) SpeechDownloads()
}

/** The language packs on this phone, each with its space and Remove (as the Kokoro row). */
@Composable
private fun SpeechDownloads() {
    val context = LocalContext.current
    LaunchedEffect(Unit) { TinyAsrPacks.all().forEach { it.refresh(context) } }
    val installed = TinyAsrPacks.all().filter { it.state is SpeechPackState.Ready }
    if (installed.isEmpty()) return
    val names = remember { SpeechLanguage.available.groupBy({ TinyAsr.resolve(it.tag)?.pack?.id }, { it.shortLabel }) }
    SLabel("Speech downloads")
    SCard {
        installed.forEachIndexed { i, pack ->
            if (i > 0) SDivider()
            SRow(
                names[pack.id].orEmpty().distinct().joinToString(", "), "voice_speechPack_${pack.id}",
                detail = "On this phone · ${VoicePackManager.megabytes(pack.bytesOnDisk(context))}", chevron = false,
                trailing = ({
                    com.allternit.core.design.HoldDeleteButton(localCancellationKey = "speech-pack:${pack.id}", localTitle = "Remove speech download", onClick = { pack.remove(context) }, modifier = Modifier.testTag("voice_speechRemove_${pack.id}")) { Text("Remove", color = AllternitTheme.colors.textSecondary) }
                }),
            )
        }
    }
}

@Composable
private fun List<Triple<String, String, String>>.ListeningChoices() {
    val context = LocalContext.current
    forEachIndexed { i, (id, title, detail) ->
        if (i > 0) SDivider()
        val on = VoicePrefs.listening == id
        SRow(
            title, "voice_listening_$id", detail = detail, chevron = false,
            onClick = { VoicePrefs.setListening(context, id) },
            trailing = ({ Check(on) }),
        )
    }
}

@Composable
private fun Check(on: Boolean) {
    Text(if (on) "✓" else "", color = AllternitTheme.colors.accentPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.semantics { selected = on })
}

/** "On this phone", "Downloading 41%": the download behind a speech language. */
private fun downloadLine(pack: TinyAsrPack?): String = when (val s = pack?.state) {
    null -> "Not available on this phone yet"
    is SpeechPackState.Ready -> "On this phone"
    is SpeechPackState.Downloading -> "Downloading ${s.percent}%"
    is SpeechPackState.Waiting -> "Waiting for Wi-Fi"
    is SpeechPackState.Failed -> "Download failed"
    is SpeechPackState.Missing -> "Not downloaded"
}

/** The chosen speech language with its download; a tap opens [SpeechLanguagePage]. */
@Composable
private fun SpeechLanguageRow(onPick: () -> Unit) {
    val context = LocalContext.current
    val pack = TinyAsrPacks.current()
    var asking by remember { mutableStateOf(false) }
    if (asking) SpeechMobileDataDialog { asking = false }
    LaunchedEffect(pack) { TinyAsrPacks.prepare(context) }
    SCard(Modifier.padding(bottom = 12.dp)) {
        SRow("Speech language", "voice_speechLanguage", detail = downloadLine(pack), value = VoicePrefs.speechLanguage?.label ?: TinyAsr.currentName(), onClick = onPick)
        if (pack != null) when (val s = pack.state) {
            is SpeechPackState.Waiting -> {
                SDivider()
                SRow("Use mobile data", "voice_speechMobileData", detail = "${VoicePackManager.megabytes(pack.totalBytes)}, one time", chevron = false,
                    onClick = { VoicePrefs.setSpeechOnMobileData(context, pack.id, true); TinyAsrPacks.download(context) })
            }
            is SpeechPackState.Failed -> {
                SError(s.message)
                SDivider()
                SRow("Try again", "voice_speechRetry", chevron = false, onClick = { TinyAsrPacks.download(context) })
            }
            is SpeechPackState.Missing -> if (VoicePrefs.isSpeechRemoved(pack.id)) {
                SDivider()
                SRow("Download", "voice_speechDownload", detail = "${VoicePackManager.megabytes(pack.totalBytes)}, one time", chevron = false,
                    onClick = { TinyAsrPacks.download(context); if (TinyAsrPacks.mustAskAboutMobileData(context, again = true)) asking = true })
            }
            else -> {}
        }
    }
}

/** Settings › Speech › Speech language: picking a language downloads it. Languages on the phone come first. */
@Composable
internal fun SpeechLanguagePage(back: () -> Unit) {
    BackHandler(onBack = back)
    val context = LocalContext.current
    var asking by remember { mutableStateOf(false) }
    // The order is set when the page opens, so a row doesn't move while it downloads.
    val languages = remember {
        SpeechLanguage.available.mapNotNull { l -> TinyAsr.resolve(l.tag)?.let { l to TinyAsrPacks.of(it) } }.sortedByDescending { (_, pack) -> pack.isInstalled(context) }
    }
    LaunchedEffect(Unit) { languages.map { it.second }.distinct().forEach { it.refresh(context) } }
    fun pick(language: SpeechLanguage?) {
        VoicePrefs.setLanguage(context, language)
        TinyAsrPacks.download(context)
        if (TinyAsrPacks.mustAskAboutMobileData(context, again = true)) asking = true
    }
    SPage("Speech language", tag = "settingsSpeechLanguage", onBack = back) {
        SCard {
            val system = VoicePrefs.speechLanguage == null
            SRow("System default", "voice_language_system", detail = if (system) "${TinyAsr.currentName()} · ${downloadLine(TinyAsrPacks.current())}" else null,
                chevron = false, onClick = { pick(null) }, trailing = ({ Check(system) }))
            languages.forEach { (language, pack) ->
                SDivider()
                val on = VoicePrefs.speechLanguage == language
                val detail = if (on) downloadLine(pack) else if (pack.state is SpeechPackState.Ready) null else "Download when picked"
                SRow(language.label, "voice_language_${language.tag}", detail = detail, chevron = false, onClick = { pick(language) }, trailing = ({ Check(on) }))
            }
        }
    }
    if (asking) SpeechMobileDataDialog(onDone = { asking = false })
}

/** iOS ReplyVoiceSection. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun ReplyVoiceSection() {
    val context = LocalContext.current
    val c = AllternitTheme.colors
    val pack = VoicePackManager.kokoro
    LaunchedEffect(Unit) { VoicePrefs.load(context); pack.refresh(context) }
    val megabytes = VoicePackManager.megabytes(VoicePack.kokoro.totalBytes)
    val voiceId = KokoroVoices.resolve(null, VoicePrefs.kokoroVoice)

    SLabel("Reply voice")
    if (!DeviceVoice.linked || !DeviceVoice.KOKORO_ALLOWED) {
        SNote("Replies use the phone's built-in voice. The on-device Kokoro voice isn't available on Android yet.")
        return
    }
    SNote("Bots answer in Kokoro, a natural voice that runs on this phone. It downloads once ($megabytes, on Wi-Fi unless you tap Download). Until then, and if this phone runs low on memory, the built-in voice reads replies.")
    SNote("Kokoro reads text through espeak-ng, which is free software under the GNU GPL version 3 or later. Its source is at github.com/espeak-ng/espeak-ng.")
    val state = pack.state
    SCard {
        SRow(
            "Kokoro voice", "voice_kokoroPack",
            detail = when (state) {
                is VoicePackState.Ready -> "On this phone · ${VoicePackManager.megabytes(pack.bytesOnDisk(context))}"
                is VoicePackState.Downloading -> "Downloading · ${VoicePackManager.megabytes((state.progress * VoicePack.kokoro.totalBytes).toLong())} of $megabytes"
                is VoicePackState.Paused -> "Paused · ${VoicePackManager.megabytes((state.progress * VoicePack.kokoro.totalBytes).toLong())} of $megabytes"
                else -> megabytes
            },
            chevron = false,
            trailing = ({
                when (state) {
                    is VoicePackState.Ready -> com.allternit.core.design.HoldDeleteButton(localCancellationKey = "voice-pack:kokoro", localTitle = "Remove voice download", onClick = { pack.remove(context) }, modifier = Modifier.testTag("voice_kokoroRemove")) { Text("Remove", color = c.textSecondary) }
                    is VoicePackState.Downloading -> Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        val pct = (state.progress * 100).toInt()
                        LinearProgressIndicator(progress = { state.progress.toFloat() }, modifier = Modifier.width(64.dp).semantics { contentDescription = "Downloading, $pct percent" })
                        Text("$pct%", color = c.textSecondary, fontSize = 13.sp, fontFamily = FontFamily.Monospace)
                        TextButton(onClick = { pack.pause() }, modifier = Modifier.testTag("voice_kokoroPause")) { Text("Pause") }
                    }
                    is VoicePackState.Paused -> Row(verticalAlignment = Alignment.CenterVertically) {
                        TextButton(onClick = { pack.cancel(context) }, modifier = Modifier.testTag("voice_kokoroCancel")) { Text("Cancel", color = c.textSecondary) }
                        TextButton(onClick = { pack.install(context, cellular = true) }, modifier = Modifier.testTag("voice_kokoroResume")) { Text("Resume") }
                    }
                    else -> TextButton(onClick = { pack.install(context, cellular = true) }, modifier = Modifier.testTag("voice_kokoroDownload")) { Text("Download") }
                }
            }),
        )
    }
    (state as? VoicePackState.Failed)?.let { SError(it.message) }
    SNote("Voice for bots that don't have their own:")
    // iOS ReplyVoiceSection: LazyVGrid(.adaptive(minimum: 104), spacing 8) — chips fill the row,
    // and a long label shrinks to 80% (minimumScaleFactor 0.8) before it is cut off.
    BoxWithConstraints(Modifier.fillMaxWidth().padding(horizontal = 2.dp)) {
        val columns = maxOf(1, ((maxWidth + 8.dp) / (104.dp + 8.dp)).toInt())
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            KokoroVoices.all.chunked(columns).forEach { row ->
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    row.forEach { id ->
                        val on = id == voiceId
                        Box(
                            Modifier.weight(1f).heightIn(min = 36.dp)
                                .border(if (on) 2.dp else 1.dp, if (on) c.accentPrimary else c.borderSubtle, RoundedCornerShape(10.dp))
                                .clickable(role = Role.Button) { VoicePrefs.setKokoroVoice(context, id) }
                                .semantics { selected = on }
                                .testTag("voice_kokoroChip_$id"),
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(
                                KokoroVoices.label(id), maxLines = 1, softWrap = false, overflow = TextOverflow.Ellipsis,
                                autoSize = TextAutoSize.StepBased(minFontSize = 10.5.sp, maxFontSize = 13.sp, stepSize = 0.5.sp),
                                fontWeight = if (on) FontWeight.SemiBold else FontWeight.Normal,
                                color = if (on) c.accentPrimary else c.textPrimary,
                                modifier = Modifier.padding(horizontal = 6.dp),
                            )
                        }
                    }
                    // Keep the last row's chips the same width as the rows above.
                    repeat(columns - row.size) { Spacer(Modifier.weight(1f)) }
                }
            }
        }
    }
}
