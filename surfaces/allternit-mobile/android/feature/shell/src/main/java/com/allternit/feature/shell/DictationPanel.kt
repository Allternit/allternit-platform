package com.allternit.feature.shell

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR
import com.allternit.feature.chat.voice.SpeechListener
import com.allternit.feature.chat.voice.TinyAsr
import com.allternit.feature.chat.voice.TinyAsrPacks
import com.allternit.feature.chat.voice.VoicePrefs
import kotlinx.coroutines.delay

private val StopRed = Color(0xFFD64545)
private val WaveColors = listOf(Color(0xFF6F7FF0), Color(0xFFC96442), Color(0xFFFF8A3D))

/**
 * Polish 6.7: the "Listening" panel under the composer while dictating (clip: Cancel / stop / Keep
 * mine). No rewrite model: [level] is the live mic level (Dictation.micLevel, 0..1). The waveform is
 * a thin multi-colour line of the last ~48 samples; the border glows while speech is heard.
 * Cancel discards what this dictation added, Stop keeps it and offers Undo, Keep mine keeps it.
 * [label] says what the recognizer is doing; [languages], when set, adds the language switch. [colors] is the chat's
 * Live mode colour for the line and the glow; null keeps [WaveColors].
 */
@Composable
internal fun DictationPanel(level: Float, label: String, languages: SpeechListener?, colors: List<Color>?, onCancel: () -> Unit, onStop: () -> Unit, onKeepMine: () -> Unit) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val reduced = remember(context) {
        android.provider.Settings.Global.getFloat(context.contentResolver, android.provider.Settings.Global.ANIMATOR_DURATION_SCALE, 1f) == 0f
    }
    val latest by rememberUpdatedState(level)
    val samples = remember { mutableStateListOf<Float>().apply { repeat(SAMPLES) { add(0f) } } }
    LaunchedEffect(Unit) {
        while (true) {
            delay(60)
            samples.removeAt(0)
            samples.add(latest.coerceIn(0f, 1f))
        }
    }
    val heard = level > 0.12f
    val glow by animateFloatAsState(if (heard) 1f else 0f, if (reduced) tween(0) else tween(180), label = "dictationGlow")
    val shape = RoundedCornerShape(14.dp)
    val line = colors ?: WaveColors
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 8.dp, vertical = 8.dp)
            .clip(shape)
            .background(c.fillNeutral)
            .border(1.dp, if (glow > 0f) Brush.horizontalGradient(line.map { it.copy(alpha = 0.25f + 0.65f * glow) }) else Brush.horizontalGradient(listOf(c.borderSubtle, c.borderSubtle)), shape)
            .padding(horizontal = 12.dp, vertical = 8.dp)
            .testTag("dictationPanel")
            .semantics(mergeDescendants = false) { contentDescription = label },
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(Modifier.fillMaxWidth().heightIn(min = if (languages != null) 32.dp else 0.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(label, color = c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.Medium, modifier = Modifier.weight(1f))
            if (languages != null) LanguageSwitch(languages)
        }
        Canvas(Modifier.fillMaxWidth().height(28.dp).testTag("dictationWave")) {
            val mid = size.height / 2f
            val step = size.width / (SAMPLES - 1)
            val brush = Brush.horizontalGradient(line)
            // Thin line: each sample is a short vertical stroke, so silence reads as a flat hairline.
            for (i in 0 until SAMPLES) {
                val h = (1.5.dp.toPx() + samples[i] * (size.height - 2.dp.toPx()))
                val x = i * step
                drawLine(brush, Offset(x, mid - h / 2f), Offset(x, mid + h / 2f), strokeWidth = 1.5.dp.toPx(), cap = StrokeCap.Round)
            }
        }
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            DictationTextButton("Cancel", "dictationCancel", onCancel)
            Spacer(Modifier.weight(1f))
            Box(
                modifier = Modifier
                    .size(44.dp)
                    .clip(CircleShape)
                    .testTag("dictationStop")
                    .clickable(role = Role.Button, onClickLabel = "Stop dictation", onClick = onStop)
                    .semantics { contentDescription = "Stop dictation" },
                contentAlignment = Alignment.Center,
            ) { Box(Modifier.size(28.dp).clip(CircleShape).background(StopRed), contentAlignment = Alignment.Center) { Box(Modifier.size(10.dp).clip(RoundedCornerShape(2.dp)).background(Color.White)) } }
            Spacer(Modifier.weight(1f))
            DictationTextButton("Keep mine", "dictationKeepMine", onKeepMine)
        }
    }
}

private const val SAMPLES = 48

/** The language being heard; the menu holds the ones already on this phone (Settings › Speech downloads more). */
@Composable
private fun LanguageSwitch(listener: SpeechListener) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    var open by remember { mutableStateOf(false) }
    val languages = remember { TinyAsrPacks.installedLanguages(context) }
    val now = TinyAsr.current()?.code
    Box {
        Row(
            Modifier.clip(RoundedCornerShape(50)).testTag("dictationLanguageSwitch")
                .clickable(role = Role.Button, onClickLabel = "Change speech language") { open = true }
                .heightIn(min = 32.dp).padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Text(VoicePrefs.speechLanguage?.shortLabel ?: TinyAsr.currentName(), color = c.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.Medium)
            Icon(painterResource(DesignR.drawable.ph_caret_down), contentDescription = null, tint = c.textSecondary, modifier = Modifier.size(10.dp))
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }, containerColor = c.bgPrimary, shape = RoundedCornerShape(16.dp)) {
            languages.forEach { language ->
                DropdownMenuItem(
                    text = { Text(language.shortLabel, color = c.textPrimary, fontSize = 14.sp) },
                    trailingIcon = if (TinyAsr.resolve(language.tag)?.code == now) ({ Icon(painterResource(DesignR.drawable.ph_check), contentDescription = "Selected", tint = c.textPrimary, modifier = Modifier.size(14.dp)) }) else null,
                    onClick = { open = false; listener.switchLanguage(language) },
                )
            }
        }
    }
}

@Composable
private fun DictationTextButton(label: String, tag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Text(
        label,
        color = c.textPrimary,
        fontSize = 14.sp,
        fontWeight = FontWeight.Medium,
        modifier = Modifier
            .heightIn(min = 44.dp)
            .clip(RoundedCornerShape(10.dp))
            .testTag(tag)
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 12.dp),
    )
}

/** The pill that floats over the composer right after dictation stops; one tap restores the text before it. */
@Composable
internal fun UndoDictationPill(onUndo: () -> Unit) {
    val c = AllternitTheme.colors
    Text(
        "Undo dictation",
        color = c.textPrimary,
        fontSize = 13.sp,
        fontWeight = FontWeight.Medium,
        modifier = Modifier
            .heightIn(min = 44.dp)
            .padding(vertical = 4.dp)
            .clip(RoundedCornerShape(50))
            .background(c.fillNeutral)
            .border(1.dp, c.borderSubtle, RoundedCornerShape(50))
            .testTag("dictationUndo")
            .clickable(role = Role.Button, onClick = onUndo)
            .padding(horizontal = 14.dp, vertical = 10.dp),
    )
}
