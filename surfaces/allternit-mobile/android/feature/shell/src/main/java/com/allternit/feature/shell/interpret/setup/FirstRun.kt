package com.allternit.feature.shell.interpret.setup

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.shell.interpret.InterpretDeviceProfile
import com.allternit.feature.shell.interpret.interpretLanguages

internal const val FIRST_RUN_CONSENT_VERSION = "interpret-consent-2026-12"

/** languages = [mine, other]. deviceProfile is null when the person skipped the device check. */
internal data class FirstRunResult(val languages: List<String>, val consentVersion: String, val consentAt: String, val deviceProfile: InterpretDeviceProfile?, val duplex: SetupDuplex?)

private enum class RunStep { Language, Other, Device, Consent, Declined, Practice, Done }
private val DOTS = listOf(RunStep.Language, RunStep.Other, RunStep.Device, RunStep.Consent, RunStep.Practice, RunStep.Done)
private val ORDER = listOf("so", "am", "om", "ar", "es", "en")

/** Canned sample captions only: local fixture, no network, no model call, not reviewed by a native speaker. */
private val SAMPLE_CAPTION = mapOf(
    "en" to "Hello, how can I help you today?",
    "so" to "Salaan, maxaan kaa caawin karaa maanta?",
    "am" to "ሰላም፣ ዛሬ እንዴት ልረዳዎት እችላለሁ?",
    "om" to "Akkam, har'a akkamitti isin gargaaruu danda'a?",
    "ar" to "مرحباً، كيف يمكنني مساعدتك اليوم؟",
    "es" to "Hola, ¿en qué puedo ayudarte hoy?",
)

@Composable
private fun LanguageTile(code: String, voice: SetupVoice, onPick: () -> Unit) {
    val name = interpretLanguages.getValue(code)
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        SetupDirection(code) {
            FilledTonalButton(onClick = onPick, modifier = Modifier.weight(1f).heightIn(min = 64.dp)) { Text(name, style = MaterialTheme.typography.titleLarge) }
        }
        SetupIconButton(com.allternit.core.design.R.drawable.ph_speaker_high, "Play in $name") { voice.speak("firstRun.pickYourLanguage", code) }
    }
}

@Composable
internal fun FirstRun(initialLanguage: String, onDone: (FirstRunResult) -> Unit, onCancel: () -> Unit) {
    val voice = rememberSetupVoice()
    var stepName by rememberSaveable { mutableStateOf(RunStep.Language.name) }
    var mine by rememberSaveable { mutableStateOf(initialLanguage) }
    var other by rememberSaveable { mutableStateOf<String?>(null) }
    var consentAt by rememberSaveable { mutableStateOf<String?>(null) }
    var device by remember { mutableStateOf<DeviceCheckResult?>(null) }
    val step = RunStep.valueOf(stepName)
    fun go(s: RunStep) { voice.stop(); stepName = s.name }
    // The very first screen is in the app language; later screens are in the language the person picked.
    val language = if (step == RunStep.Language) initialLanguage else mine
    fun back() {
        when (step) {
            RunStep.Language -> onCancel()
            RunStep.Other -> go(RunStep.Language)
            RunStep.Device -> go(RunStep.Other)
            RunStep.Consent -> go(RunStep.Device)
            RunStep.Declined, RunStep.Practice -> go(RunStep.Consent)
            RunStep.Done -> go(RunStep.Practice)
        }
    }
    BackHandler { back() }
    val dotIndex = DOTS.indexOf(if (step == RunStep.Declined) RunStep.Consent else step)

    SetupDirection(language) {
        Column(Modifier.fillMaxSize().background(AllternitTheme.colors.bgPrimary).statusBarsPadding().navigationBarsPadding().imePadding().verticalScroll(rememberScrollState()).padding(20.dp).semantics { contentDescription = "Set up translation" },
            verticalArrangement = Arrangement.spacedBy(20.dp)) {
            SetupDots(DOTS.size, dotIndex)
            when (step) {
                RunStep.Language -> {
                    SetupPromptRow("firstRun.welcome", language, voice, autoSpeak = true)
                    ORDER.forEach { code -> LanguageTile(code, voice) { mine = code; go(RunStep.Other) } }
                }
                RunStep.Other -> {
                    SetupPromptRow("firstRun.pickOtherLanguage", mine, voice, autoSpeak = true)
                    ORDER.filter { it != mine }.forEach { code -> LanguageTile(code, voice) { other = code; go(RunStep.Device) } }
                    SetupBack(::back)
                }
                RunStep.Device -> {
                    Icon(painterResource(com.allternit.core.design.R.drawable.ph_microphone), "Microphone and headset", Modifier.size(36.dp))
                    DeviceCheck(language = mine, voice = voice, onDone = { device = it; go(RunStep.Consent) }, onClose = ::back)
                    // Never trap anyone in setup: the check can be skipped and run again from the Interpret menu.
                    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.CenterEnd) { SetupIconButton(com.allternit.core.design.R.drawable.ph_arrow_right, "Skip the device check for now") { device = null; go(RunStep.Consent) } }
                }
                RunStep.Consent -> {
                    SetupPromptRow("firstRun.consentExplain", mine, voice, autoSpeak = true)
                    SetupPromptRow("firstRun.consentQuestion", mine, voice)
                    SetupYesNo(onYes = { consentAt = java.time.Instant.now().toString(); go(RunStep.Practice) }, onNo = { consentAt = null; go(RunStep.Declined) })
                    SetupBack(::back)
                }
                RunStep.Declined -> {
                    SetupPromptRow("firstRun.consentDeclined", mine, voice, autoSpeak = true)
                    Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                        SetupIconButton(com.allternit.core.design.R.drawable.ph_arrow_left, "Back", SetupYesGreen) { go(RunStep.Consent) }
                        SetupIconButton(com.allternit.core.design.R.drawable.ph_x, "Close") { onCancel() }
                    }
                }
                RunStep.Practice -> {
                    SetupPromptRow("firstRun.practiceIntro", mine, voice, autoSpeak = true)
                    Column(Modifier.fillMaxWidth().semantics { contentDescription = "Sample" }, verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        Text("Sample only", style = MaterialTheme.typography.labelMedium, color = AllternitTheme.colors.textSecondary)
                        listOfNotNull(mine, other).forEach { code ->
                            val caption = SAMPLE_CAPTION.getValue(code)
                            SetupDirection(code) {
                                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                                    Text(caption, Modifier.weight(1f), style = MaterialTheme.typography.titleMedium)
                                    SetupIconButton(com.allternit.core.design.R.drawable.ph_speaker_high, "Play sample in ${interpretLanguages.getValue(code)}") { voice.speakText(caption, code) }
                                }
                            }
                        }
                        Text("This is a sample, not a real translation. Nothing was sent.", style = MaterialTheme.typography.bodySmall, color = AllternitTheme.colors.textSecondary)
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                        SetupBack(::back)
                        SetupIconButton(com.allternit.core.design.R.drawable.ph_check_bold, "Next", SetupYesGreen) { go(RunStep.Done) }
                    }
                }
                RunStep.Done -> {
                    SetupPromptRow("firstRun.done", mine, voice, autoSpeak = true)
                    Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                        SetupBack(::back)
                        SetupIconButton(com.allternit.core.design.R.drawable.ph_check_bold, "Done", SetupYesGreen) {
                            val second = other; val at = consentAt
                            if (second != null && at != null) onDone(FirstRunResult(listOf(mine, second), FIRST_RUN_CONSENT_VERSION, at, device?.deviceProfile, device?.duplex))
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun SetupBack(onBack: () -> Unit) = SetupIconButton(com.allternit.core.design.R.drawable.ph_arrow_left, "Back", onClick = onBack)
