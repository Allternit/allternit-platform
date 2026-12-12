package com.allternit.feature.shell.interpret.setup

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.AudioAttributes
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioTrack
import android.media.MediaRecorder
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.progressBarRangeInfo
import androidx.compose.ui.semantics.ProgressBarRangeInfo
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.rememberReducedMotion
import com.allternit.feature.shell.interpret.InterpretAudioRoute
import com.allternit.feature.shell.interpret.InterpretDeviceClass
import com.allternit.feature.shell.interpret.InterpretDeviceProfile
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.max
import kotlin.math.min
import kotlin.math.sin
import kotlin.math.sqrt

internal enum class SetupDuplex(val wire: String) { Full("full"), Half("half") }

/** deviceProfile goes into InterpretProfile; duplex stays on this device (the profile contract has no field for it). */
internal data class DeviceCheckResult(val deviceProfile: InterpretDeviceProfile, val inputId: Int, val outputId: Int, val duplex: SetupDuplex)

private enum class CheckStep { Pick, Tone, Echo, Result }
private val STEPS = CheckStep.entries

// Numeric AudioDeviceInfo types newer than minSdk 26 are listed as literals: BLE headset 26, BLE speaker 27, BLE broadcast 30.
private val BLUETOOTH_TYPES = setOf(AudioDeviceInfo.TYPE_BLUETOOTH_SCO, AudioDeviceInfo.TYPE_BLUETOOTH_A2DP, 26, 27, 30)
private val WIRED_TYPES = setOf(AudioDeviceInfo.TYPE_WIRED_HEADSET, AudioDeviceInfo.TYPE_WIRED_HEADPHONES, AudioDeviceInfo.TYPE_LINE_ANALOG, AudioDeviceInfo.TYPE_LINE_DIGITAL, AudioDeviceInfo.TYPE_AUX_LINE)
private val USB_TYPES = setOf(AudioDeviceInfo.TYPE_USB_DEVICE, AudioDeviceInfo.TYPE_USB_HEADSET, AudioDeviceInfo.TYPE_USB_ACCESSORY)
private val BUILTIN_TYPES = setOf(AudioDeviceInfo.TYPE_BUILTIN_MIC, AudioDeviceInfo.TYPE_BUILTIN_EARPIECE, AudioDeviceInfo.TYPE_BUILTIN_SPEAKER)
private val SYSTEM_TYPES = setOf(AudioDeviceInfo.TYPE_HDMI, AudioDeviceInfo.TYPE_HDMI_ARC)

internal fun setupRoute(d: AudioDeviceInfo): InterpretAudioRoute = when (d.type) {
    in BLUETOOTH_TYPES -> InterpretAudioRoute.Bluetooth
    in WIRED_TYPES -> InterpretAudioRoute.Wired
    in USB_TYPES -> InterpretAudioRoute.Usb
    AudioDeviceInfo.TYPE_BUILTIN_SPEAKER -> InterpretAudioRoute.Speakerphone
    in SYSTEM_TYPES -> InterpretAudioRoute.SystemAudio
    else -> InterpretAudioRoute.Builtin
}

private fun routeIcon(route: InterpretAudioRoute): Int = when (route) {
    InterpretAudioRoute.Builtin -> com.allternit.core.design.R.drawable.ph_phone
    InterpretAudioRoute.Speakerphone -> com.allternit.core.design.R.drawable.ph_speaker_high
    InterpretAudioRoute.Bluetooth -> com.allternit.core.design.R.drawable.ph_waveform // the design set has no Bluetooth glyph; the route word is shown beside it
    InterpretAudioRoute.Wired -> com.allternit.core.design.R.drawable.ph_plug
    InterpretAudioRoute.Usb -> com.allternit.core.design.R.drawable.ph_plugs_connected
    InterpretAudioRoute.SystemAudio -> com.allternit.core.design.R.drawable.ph_monitor
}

private fun routeWord(route: InterpretAudioRoute) = when (route) {
    InterpretAudioRoute.Builtin -> "Phone"; InterpretAudioRoute.Speakerphone -> "Speaker"; InterpretAudioRoute.Bluetooth -> "Bluetooth"
    InterpretAudioRoute.Wired -> "Wired"; InterpretAudioRoute.Usb -> "USB"; InterpretAudioRoute.SystemAudio -> "System"
}

private val HIDDEN_TYPES = setOf(AudioDeviceInfo.TYPE_TELEPHONY, AudioDeviceInfo.TYPE_REMOTE_SUBMIX, AudioDeviceInfo.TYPE_BUS)
private fun listDevices(am: AudioManager, flag: Int): List<AudioDeviceInfo> = am.getDevices(flag).filter { it.type !in HIDDEN_TYPES }
/** Phone speaker (not earpiece) listed first for outputs so the default pick is audible. */
private fun orderedOutputs(am: AudioManager) = listDevices(am, AudioManager.GET_DEVICES_OUTPUTS).sortedBy { if (it.type == AudioDeviceInfo.TYPE_BUILTIN_EARPIECE) 1 else 0 }

private fun deviceLabel(d: AudioDeviceInfo, input: Boolean): String {
    val route = setupRoute(d)
    return if (route == InterpretAudioRoute.Builtin || route == InterpretAudioRoute.Speakerphone) (if (input) "Phone microphone" else if (d.type == AudioDeviceInfo.TYPE_BUILTIN_EARPIECE) "Phone earpiece" else "Phone speaker")
    else d.productName?.toString()?.takeIf { it.isNotBlank() } ?: routeWord(route)
}

/** Live capture state shared by the level meter and the echo test. Written from the capture thread. */
private class MicProbe { var level by mutableStateOf(0f); @Volatile var band = 0.0; @Volatile var running = false }

/** Mean Goertzel power over the 1.8-3.2 kHz chirp band, normalised to full scale. */
private fun bandEnergy(buf: ShortArray, n: Int, rate: Int): Double {
    var total = 0.0
    val freqs = doubleArrayOf(1800.0, 2100.0, 2400.0, 2700.0, 3000.0, 3200.0)
    for (f in freqs) {
        val k = 2 * cos(2 * PI * f / rate); var s1 = 0.0; var s2 = 0.0
        for (i in 0 until n) { val s = buf[i] / 32768.0 + k * s1 - s2; s2 = s1; s1 = s }
        total += (s1 * s1 + s2 * s2 - k * s1 * s2) / (n.toDouble() * n)
    }
    return total / freqs.size
}

private suspend fun captureLoop(probe: MicProbe, device: AudioDeviceInfo?, stepped: Boolean) = withContext(Dispatchers.IO) {
    val rate = 16000; val block = 1024
    val minBuffer = AudioRecord.getMinBufferSize(rate, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
    if (minBuffer <= 0) return@withContext
    val rec = try { AudioRecord(MediaRecorder.AudioSource.MIC, rate, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, max(minBuffer, block * 4)) } catch (_: Throwable) { null }
    if (rec == null || rec.state != AudioRecord.STATE_INITIALIZED) { rec?.release(); return@withContext }
    val buf = ShortArray(block)
    try {
        if (device != null) rec.setPreferredDevice(device)
        rec.startRecording(); probe.running = true
        while (isActive) {
            val n = rec.read(buf, 0, block)
            if (n <= 0) { delay(20); continue }
            var sum = 0.0; for (i in 0 until n) { val v = buf[i] / 32768.0; sum += v * v }
            val l = min(1.0, sqrt(sum / n) * 6).toFloat()
            probe.level = if (stepped) Math.round(l * 5) / 5f else l
            probe.band = bandEnergy(buf, n, rate)
        }
    } catch (e: CancellationException) { throw e } catch (_: Throwable) { /* device went away: meter stays at 0 */ }
    finally { probe.running = false; probe.level = 0f; runCatching { rec.stop() }; rec.release() }
}

/** 660 Hz tone (0.8 s) or 1.8 to 3.2 kHz chirp (1 s) on the picked output. Blocks only the calling coroutine. */
private suspend fun playSignal(output: AudioDeviceInfo?, chirp: Boolean) = withContext(Dispatchers.IO) {
    val rate = 44100; val dur = if (chirp) 1.0 else 0.8; val n = (rate * dur).toInt()
    val pcm = ShortArray(n) { i ->
        val t = i / rate.toDouble()
        val phase = if (chirp) 2 * PI * (1800 * t + 700 * t * t / dur) else 2 * PI * 660 * t
        val env = min(1.0, min(t / 0.05, (dur - t) / 0.08)).coerceAtLeast(0.0)
        (sin(phase) * env * 0.4 * 32767).toInt().toShort()
    }
    val track = AudioTrack.Builder()
        .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_SONIFICATION).build())
        .setAudioFormat(AudioFormat.Builder().setEncoding(AudioFormat.ENCODING_PCM_16BIT).setSampleRate(rate).setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build())
        .setBufferSizeInBytes(n * 2).setTransferMode(AudioTrack.MODE_STATIC).build()
    try {
        if (output != null) track.setPreferredDevice(output)
        track.write(pcm, 0, n); track.play()
        delay((dur * 1000).toLong() + 100)
    } finally { runCatching { track.stop() }; track.release() }
}

@Composable
private fun DeviceRow(d: AudioDeviceInfo, input: Boolean, on: Boolean, pick: () -> Unit) {
    val route = setupRoute(d); val label = deviceLabel(d, input)
    val description = "${routeWord(route)} ${if (input) "microphone" else "speaker"}: $label${if (on) ", selected" else ""}"
    Row(Modifier.fillMaxWidth().heightIn(min = SETUP_TARGET_DP.dp).clickable(onClick = pick).semantics(mergeDescendants = true) { role = Role.RadioButton; selected = on; contentDescription = description }.padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        Icon(painterResource(routeIcon(route)), null, Modifier.size(28.dp))
        Column(Modifier.weight(1f)) { Text(label, style = MaterialTheme.typography.bodyLarge); Text(routeWord(route), style = MaterialTheme.typography.labelSmall, color = AllternitTheme.colors.textSecondary) }
        if (on) Icon(painterResource(com.allternit.core.design.R.drawable.ph_check_circle_fill), null, Modifier.size(24.dp), tint = SetupYesGreen)
    }
}

@Composable
private fun LevelMeter(level: Float) {
    LinearProgressIndicator(progress = { level }, modifier = Modifier.fillMaxWidth().height(12.dp).semantics { contentDescription = "Microphone level"; progressBarRangeInfo = ProgressBarRangeInfo(level, 0f..1f) })
}

/**
 * Pick devices, hear a tone, run a chirp echo test. Calls [onDone] with a recommendation:
 * a headset, or half-duplex (take turns) when the speaker bleeds into the microphone.
 */
@Composable
internal fun DeviceCheck(language: String, onDone: (DeviceCheckResult) -> Unit, onClose: () -> Unit, voice: SetupVoice = rememberSetupVoice()) {
    val context = LocalContext.current
    val am = remember { context.getSystemService(Context.AUDIO_SERVICE) as AudioManager }
    val scope = rememberCoroutineScope()
    val stepped = rememberReducedMotion()
    var step by remember { mutableStateOf(CheckStep.Pick) }
    var inputs by remember { mutableStateOf(listDevices(am, AudioManager.GET_DEVICES_INPUTS)) }
    var outputs by remember { mutableStateOf(orderedOutputs(am)) }
    var inputId by remember { mutableStateOf(-1) }
    var outputId by remember { mutableStateOf(-1) }
    var micGranted by remember { mutableStateOf(context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) }
    var asked by remember { mutableStateOf(false) }
    var heard by remember { mutableStateOf<Boolean?>(null) }
    var echo by remember { mutableStateOf<Boolean?>(null) }
    var echoUnavailable by remember { mutableStateOf(false) }
    var echoRunning by remember { mutableStateOf(false) }
    var duplex by remember { mutableStateOf(SetupDuplex.Full) }
    var pendingResult by remember { mutableStateOf<DeviceCheckResult?>(null) }
    val probe = remember { MicProbe() }
    var toneJob by remember { mutableStateOf<Job?>(null) }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { micGranted = it }

    val input = inputs.firstOrNull { it.id == inputId } ?: inputs.firstOrNull()
    val output = outputs.firstOrNull { it.id == outputId } ?: outputs.firstOrNull()
    val outputRoute = output?.let(::setupRoute)
    val echoRoute = outputRoute == InterpretAudioRoute.Builtin || outputRoute == InterpretAudioRoute.Speakerphone

    DisposableEffect(am) {
        val callback = object : AudioDeviceCallback() {
            override fun onAudioDevicesAdded(added: Array<out AudioDeviceInfo>) { inputs = listDevices(am, AudioManager.GET_DEVICES_INPUTS); outputs = orderedOutputs(am) }
            override fun onAudioDevicesRemoved(removed: Array<out AudioDeviceInfo>) { inputs = listDevices(am, AudioManager.GET_DEVICES_INPUTS); outputs = orderedOutputs(am) }
        }
        am.registerAudioDeviceCallback(callback, null)
        onDispose { am.unregisterAudioDeviceCallback(callback); voice.stop() }
    }
    LaunchedEffect(Unit) { if (!micGranted && !asked) { asked = true; permission.launch(Manifest.permission.RECORD_AUDIO) } }
    val capturing = micGranted && (step == CheckStep.Pick || step == CheckStep.Echo)
    LaunchedEffect(capturing, input?.id) { if (capturing) captureLoop(probe, input, stepped) }

    fun playTone() { toneJob?.cancel(); toneJob = scope.launch { try { playSignal(output, false) } catch (e: CancellationException) { throw e } catch (_: Throwable) { /* silent device */ } } }
    fun runEcho() {
        if (echoRunning) return
        echoRunning = true; echo = null; echoUnavailable = false
        scope.launch {
            try {
                if (!probe.running) { delay(400) }
                if (!probe.running) { echoUnavailable = true; return@launch }
                var floor = 0.0
                repeat(5) { delay(60); floor += probe.band / 5 }
                val chirp = launch { try { playSignal(output, true) } catch (e: CancellationException) { throw e } catch (_: Throwable) { } }
                var peak = 0.0
                val end = System.nanoTime() + 1_100_000_000L
                while (System.nanoTime() < end) { peak = max(peak, probe.band); delay(20) }
                chirp.cancel()
                echo = peak > max(floor * 8, 1e-9)
            } finally { echoRunning = false }
        }
    }
    fun finish(d: SetupDuplex) {
        val deviceClass = if (context.resources.configuration.smallestScreenWidthDp >= 600) InterpretDeviceClass.Tablet else InterpretDeviceClass.Phone
        val profile = InterpretDeviceProfile(deviceClass, input?.let(::setupRoute) ?: InterpretAudioRoute.Builtin, outputRoute ?: InterpretAudioRoute.Builtin)
        duplex = d; step = CheckStep.Result
        pendingResult = DeviceCheckResult(profile, input?.id ?: -1, output?.id ?: -1, d)
    }

    SetupDirection(language) {
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(16.dp)) {
            SetupDots(STEPS.size, STEPS.indexOf(step))
            when {
                !micGranted -> Column(Modifier.fillMaxWidth().semantics { contentDescription = "Microphone is blocked" }, horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Icon(painterResource(com.allternit.core.design.R.drawable.ph_microphone_slash), null, Modifier.size(48.dp))
                    Text("Microphone is blocked. Open Android Settings, allow the microphone for this app, then tap retry.", style = MaterialTheme.typography.bodyLarge)
                    Row(horizontalArrangement = Arrangement.spacedBy(16.dp)) {
                        SetupIconButton(com.allternit.core.design.R.drawable.ph_arrow_clockwise, "Retry") {
                            micGranted = context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED
                            if (!micGranted) permission.launch(Manifest.permission.RECORD_AUDIO)
                        }
                        SetupIconButton(com.allternit.core.design.R.drawable.ph_gear_six, "Open Android Settings") {
                            runCatching { context.startActivity(Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", context.packageName, null)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
                        }
                    }
                }
                step == CheckStep.Pick && (inputs.isEmpty() || outputs.isEmpty()) -> Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Icon(painterResource(com.allternit.core.design.R.drawable.ph_plugs), null, Modifier.size(48.dp))
                    Text("No microphone or speaker found. Plug one in.", style = MaterialTheme.typography.bodyLarge)
                    SetupIconButton(com.allternit.core.design.R.drawable.ph_arrow_clockwise, "Retry") { inputs = listDevices(am, AudioManager.GET_DEVICES_INPUTS); outputs = orderedOutputs(am) }
                }
                step == CheckStep.Pick -> {
                    Icon(painterResource(com.allternit.core.design.R.drawable.ph_microphone), "Microphone", Modifier.size(24.dp))
                    Column(Modifier.semantics { contentDescription = "Microphone" }) { inputs.forEach { d -> DeviceRow(d, true, d.id == input?.id) { inputId = d.id } } }
                    LevelMeter(probe.level)
                    Icon(painterResource(com.allternit.core.design.R.drawable.ph_speaker_high), "Speaker", Modifier.size(24.dp))
                    Column(Modifier.semantics { contentDescription = "Speaker" }) { outputs.forEach { d -> DeviceRow(d, false, d.id == output?.id) { outputId = d.id } } }
                    SetupYesNo(yesLabel = "Next", noLabel = null, onYes = { step = CheckStep.Tone; heard = null; playTone() })
                }
                step == CheckStep.Tone -> {
                    SetupPromptRow(if (heard == false) "deviceCheck.speakerTone" else "deviceCheck.didYouHear", language, voice, autoSpeak = true)
                    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { SetupIconButton(com.allternit.core.design.R.drawable.ph_play_fill, "Play sound") { playTone() } }
                    SetupYesNo(yesLabel = "Yes, I heard it", noLabel = "No", onYes = { heard = true; echo = null; step = CheckStep.Echo }, onNo = { heard = false })
                    if (heard == false) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        SetupIconButton(com.allternit.core.design.R.drawable.ph_speaker_high, "Choose another speaker") { step = CheckStep.Pick }
                        Text("Turn the volume up, or pick another speaker.", style = MaterialTheme.typography.bodyMedium)
                    }
                }
                step == CheckStep.Echo -> {
                    SetupPromptRow(if (echo == true) "deviceCheck.echoFound" else if (echo == false) "deviceCheck.allGood" else "deviceCheck.echoTest", language, voice, autoSpeak = true)
                    LevelMeter(probe.level)
                    if (echoUnavailable) Text("The microphone could not be read. Taking turns is the safe choice.", style = MaterialTheme.typography.bodyMedium)
                    when {
                        echo == null && !echoUnavailable -> Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { SetupIconButton(com.allternit.core.design.R.drawable.ph_microphone, "Start echo test", enabled = !echoRunning) { runEcho() } }
                        echo == true && echoRoute -> {
                            SetupPromptRow("deviceCheck.useHeadset", language, voice)
                            Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { SetupIconButton(com.allternit.core.design.R.drawable.ph_plug, "Use a headset. Back to devices", SetupYesGreen) { echo = null; step = CheckStep.Pick } }
                            SetupPromptRow("deviceCheck.halfDuplex", language, voice)
                            Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { SetupIconButton(com.allternit.core.design.R.drawable.ph_check_bold, "Take turns", SetupYesGreen) { finish(SetupDuplex.Half) } }
                        }
                        else -> Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { SetupIconButton(com.allternit.core.design.R.drawable.ph_check_bold, "Done", SetupYesGreen) { finish(if (echo == false) SetupDuplex.Full else SetupDuplex.Half) } }
                    }
                }
                else -> {
                    SetupPromptRow("deviceCheck.allGood", language, voice, autoSpeak = true)
                    Text("${routeWord(input?.let(::setupRoute) ?: InterpretAudioRoute.Builtin)} microphone · ${routeWord(outputRoute ?: InterpretAudioRoute.Builtin)} speaker · ${if (duplex == SetupDuplex.Full) "talk and listen together" else "take turns"}", style = MaterialTheme.typography.bodyMedium, color = AllternitTheme.colors.textSecondary)
                    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) { SetupIconButton(com.allternit.core.design.R.drawable.ph_check_bold, "Done", SetupYesGreen) { pendingResult?.let(onDone) } }
                }
            }
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.Start) {
                SetupIconButton(com.allternit.core.design.R.drawable.ph_arrow_left, "Back") { toneJob?.cancel(); onClose() }
            }
        }
    }
}
