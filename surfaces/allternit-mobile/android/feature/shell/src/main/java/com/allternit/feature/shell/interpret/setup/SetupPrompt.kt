package com.allternit.feature.shell.interpret.setup

import android.content.Context
import android.media.AudioAttributes
import android.media.MediaPlayer
import android.speech.tts.TextToSpeech
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.shell.interpret.InterpretWizardPrompt
import com.allternit.feature.shell.interpret.InterpretWizardPrompts
import java.util.Locale

internal val SetupYesGreen = Color(0xFF1E8E3E)
internal val SetupNoRed = Color(0xFFC62828)
internal const val SETUP_TARGET_DP = 56

/** docs/interpret-wizard-prompts.v1.json, bundled as assets/interpret-wizard-prompts.v1.json. Parsed once. */
internal object SetupPrompts {
    @Volatile private var bank: Map<String, Map<String, InterpretWizardPrompt>>? = null
    private fun load(context: Context): Map<String, Map<String, InterpretWizardPrompt>> = bank ?: synchronized(this) {
        bank ?: (runCatching {
            context.applicationContext.assets.open("interpret-wizard-prompts.v1.json").use { InterpretWizardPrompts.parse(it.readBytes().toString(Charsets.UTF_8)) }
        }.getOrDefault(emptyMap())).also { bank = it }
    }
    fun hasLanguage(context: Context, promptId: String, language: String): Boolean = load(context)[promptId]?.containsKey(language) == true
    /** The prompt in the language, else English, else null (never throws). */
    fun lookup(context: Context, promptId: String, language: String): InterpretWizardPrompt? =
        load(context)[promptId]?.let { it[language] ?: it["en"] }
}

/**
 * Speaks a wizard prompt: recorded audio when the entry has any, else Android TextToSpeech when an engine voice
 * for that locale is installed, else silent. Every call returns immediately and never throws.
 */
internal class SetupVoice(context: Context) {
    private val app = context.applicationContext
    private var ready = false
    private var pending: Pair<String, String>? = null
    private var player: MediaPlayer? = null
    private val tts: TextToSpeech? = runCatching { TextToSpeech(app) { status ->
        ready = status == TextToSpeech.SUCCESS
        pending?.let { (text, lang) -> pending = null; if (ready) say(text, lang) }
    } }.getOrNull()

    fun speak(promptId: String, language: String) {
        stop()
        val entry = SetupPrompts.lookup(app, promptId, language) ?: return
        val spokenLanguage = if (SetupPrompts.hasLanguage(app, promptId, language)) language else "en"
        if (entry.audio != null && playRecorded(entry.audio)) return
        speakText(entry.text, spokenLanguage)
    }

    /** Plain text (for example the canned practice sample). Silent when no voice exists for the language. */
    fun speakText(text: String, language: String) {
        stop()
        if (!ready) { pending = text to language; return }
        say(text, language)
    }

    private fun say(text: String, language: String) {
        runCatching {
            val engine = tts ?: return
            val locale = Locale.forLanguageTag(language)
            if (engine.isLanguageAvailable(locale) < TextToSpeech.LANG_AVAILABLE) return
            if (engine.setLanguage(locale) < TextToSpeech.LANG_AVAILABLE) return
            engine.speak(text, TextToSpeech.QUEUE_FLUSH, null, "interpret-setup")
        }
    }

    private fun playRecorded(path: String): Boolean = runCatching {
        val p = MediaPlayer()
        p.setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ASSISTANCE_ACCESSIBILITY).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
        if (path.startsWith("http")) p.setDataSource(path)
        else app.assets.openFd(path.removePrefix("/")).use { p.setDataSource(it.fileDescriptor, it.startOffset, it.length) }
        p.setOnPreparedListener { it.start() }
        p.setOnCompletionListener { it.release(); if (player === it) player = null }
        p.setOnErrorListener { m, _, _ -> m.release(); if (player === m) player = null; true }
        p.prepareAsync(); player = p
        true
    }.getOrDefault(false)

    fun stop() {
        pending = null
        runCatching { player?.release() }; player = null
        runCatching { tts?.stop() }
    }

    fun shutdown() { stop(); runCatching { tts?.shutdown() } }
}

@Composable
internal fun rememberSetupVoice(): SetupVoice {
    val context = LocalContext.current
    val voice = remember { SetupVoice(context) }
    DisposableEffect(voice) { onDispose { voice.shutdown() } }
    return voice
}

@Composable
internal fun SetupDirection(language: String, content: @Composable () -> Unit) {
    CompositionLocalProvider(LocalLayoutDirection provides if (language == "ar") LayoutDirection.Rtl else LayoutDirection.Ltr, content = content)
}

/** The prompt text with a 56 dp play button. Says nothing on its own; pass autoSpeak to speak once when shown. */
@Composable
internal fun SetupPromptRow(promptId: String, language: String, voice: SetupVoice, autoSpeak: Boolean = false) {
    val context = LocalContext.current
    val entry = remember(promptId, language) { SetupPrompts.lookup(context, promptId, language) }
    val text = entry?.text.orEmpty()
    if (autoSpeak) LaunchedEffect(promptId, language) { voice.speak(promptId, language) }
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Column(Modifier.weight(1f)) {
            Text(text, style = MaterialTheme.typography.titleLarge, color = AllternitTheme.colors.textPrimary)
            if (entry != null && !entry.reviewed && language != "en") Text("Unreviewed translation", style = MaterialTheme.typography.labelSmall, color = AllternitTheme.colors.textSecondary)
        }
        SetupIconButton(com.allternit.core.design.R.drawable.ph_speaker_high, "Play: $text") { voice.speak(promptId, language) }
    }
}

/** 56 dp round icon target. Every setup control goes through this or SetupYesNo so TalkBack gets a label. */
@Composable
internal fun SetupIconButton(icon: Int, label: String, tint: Color? = null, enabled: Boolean = true, onClick: () -> Unit) {
    FilledTonalIconButton(onClick = onClick, enabled = enabled, modifier = Modifier.size(SETUP_TARGET_DP.dp).semantics { contentDescription = label },
        colors = if (tint != null) IconButtonDefaults.filledTonalIconButtonColors(containerColor = tint, contentColor = Color.White) else IconButtonDefaults.filledTonalIconButtonColors()) {
        Icon(painterResource(icon), null, Modifier.size(28.dp))
    }
}

@Composable
internal fun SetupYesNo(yesLabel: String = "Yes", noLabel: String? = "No", onYes: () -> Unit, onNo: (() -> Unit)? = null) {
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(24.dp, Alignment.CenterHorizontally)) {
        SetupIconButton(com.allternit.core.design.R.drawable.ph_check_bold, yesLabel, SetupYesGreen, onClick = onYes)
        if (onNo != null && noLabel != null) SetupIconButton(com.allternit.core.design.R.drawable.ph_x, noLabel, SetupNoRed, onClick = onNo)
    }
}

@Composable
internal fun SetupDots(count: Int, index: Int) {
    Row(Modifier.fillMaxWidth().semantics { contentDescription = "Step ${index.coerceAtLeast(0) + 1} of $count" }, horizontalArrangement = Arrangement.spacedBy(8.dp, Alignment.CenterHorizontally)) {
        repeat(count) { i ->
            Box(Modifier.size(if (i == index) 12.dp else 8.dp).clip(CircleShape).background(if (i <= index) SetupYesGreen else AllternitTheme.colors.textSecondary.copy(alpha = .3f)))
        }
    }
}
