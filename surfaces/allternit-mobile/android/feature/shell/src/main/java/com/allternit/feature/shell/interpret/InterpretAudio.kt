package com.allternit.feature.shell.interpret

import android.content.Context
import android.media.*
import android.os.Handler
import android.os.Looper
import kotlinx.coroutines.*
import java.io.ByteArrayOutputStream
import java.io.File

/** Capture and playback have separate jobs. Backgrounding never submits captured speech. */
internal class InterpretAudio(private val context: Context, private val changed: (String) -> Unit) {
    private val manager = context.getSystemService(Context.AUDIO_SERVICE) as AudioManager
    private var recorder: AudioRecord? = null
    private var capture: Deferred<ByteArray>? = null
    @Volatile private var capturing = false
    private var player: MediaPlayer? = null
    private var audioFile: File? = null
    private var focus: AudioFocusRequest? = null
    private var focusGeneration = 0
    private var playbackGeneration = 0
    private val captureGeneration = java.util.concurrent.atomic.AtomicInteger()
    private var closed = false
    fun acquireFocus() {
        val generation = ++focusGeneration
        val request = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK)
            .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ASSISTANCE_ACCESSIBILITY).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
            .setOnAudioFocusChangeListener({ state ->
                if (!closed && generation == focusGeneration && state < 0) { stopPlayback(); changed("Playback interrupted. Tap Listen to replay.") }
            }, Handler(Looper.getMainLooper())).build()
        focus?.let { manager.abandonAudioFocusRequest(it) }
        focus = request
        require(manager.requestAudioFocus(request) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED) { "Audio focus unavailable. Try Listen again." }
    }
    private val HEADSET_TYPES = setOf(AudioDeviceInfo.TYPE_WIRED_HEADSET, AudioDeviceInfo.TYPE_BLUETOOTH_SCO, AudioDeviceInfo.TYPE_USB_HEADSET, 26)
    private val devices = object : AudioDeviceCallback() {
        override fun onAudioDevicesRemoved(removedDevices: Array<out AudioDeviceInfo>) {
            if (!closed && capturing && removedDevices.any { it.isSource && it.type in HEADSET_TYPES }) InterpretForegroundService.headsetRemoved()
            routeChanged()
        }
        override fun onAudioDevicesAdded(addedDevices: Array<out AudioDeviceInfo>) { routeChanged() }
    }
    init { manager.registerAudioDeviceCallback(devices, Handler(Looper.getMainLooper())) }
    private fun routeChanged() {
        if (!closed && (capturing || player != null || focus != null)) { cancelCapture(); stopPlayback(); changed("Audio device changed. Check your headset, then tap Talk or Listen again.") }
    }
    @Suppress("MissingPermission")
    fun start(scope: CoroutineScope, onPcm: ((ByteArray, Long) -> Unit)? = null, onEnd: (() -> Unit)? = null) {
        check(!closed)
        require(!capturing && recorder == null) { "Microphone is stopping. Try Talk again." }
        val generation = captureGeneration.incrementAndGet()
        val min = AudioRecord.getMinBufferSize(16000, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
        require(min > 0) { "device-capability-required: Microphone does not support 16 kHz audio." }
        val r = AudioRecord(MediaRecorder.AudioSource.VOICE_RECOGNITION, 16000, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, maxOf(min, 6400))
        require(r.state == AudioRecord.STATE_INITIALIZED) { r.release(); "Microphone unavailable." }
        val headset = manager.getDevices(AudioManager.GET_DEVICES_INPUTS).firstOrNull { it.type in setOf(AudioDeviceInfo.TYPE_WIRED_HEADSET, AudioDeviceInfo.TYPE_BLUETOOTH_SCO, AudioDeviceInfo.TYPE_USB_HEADSET, 26) }
        if (headset != null && !r.setPreferredDevice(headset)) changed("Headset microphone routing was unavailable. Check Android audio settings.")
        val echo = if (android.media.audiofx.AcousticEchoCanceler.isAvailable()) runCatching {
            android.media.audiofx.AcousticEchoCanceler.create(r.audioSessionId)?.apply { enabled = true }
        }.getOrNull() else null
        recorder = r; capturing = true
        try { r.startRecording() } catch (e: Exception) { capturing = false; recorder = null; r.release(); echo?.release(); throw e }
        capture = scope.async(Dispatchers.IO) {
            val output = ByteArrayOutputStream(); val bytes = ByteArray(3200)
            var heardVoice = false; var silenceMs = 0; var atMs = 0L
            val captureStart = android.os.SystemClock.elapsedRealtime()
            try {
                while (generation == captureGeneration.get() && capturing && output.size() < 960000) {
                    ensureActive(); val n = r.read(bytes, 0, minOf(bytes.size, 960000 - output.size()))
                    if (n < 0) error("Microphone capture interrupted.")
                    if (n > 0) {
                        output.write(bytes, 0, n)
                        if (generation == captureGeneration.get()) onPcm?.invoke(bytes.copyOf(n), captureStart + atMs)
                        var energy = 0L
                        for (i in 0 until n - 1 step 2) { val sample = ((bytes[i + 1].toInt() shl 8) or (bytes[i].toInt() and 255)).toShort().toInt(); energy += kotlin.math.abs(sample) }
                        val voiced = energy / maxOf(1, n / 2) > 450
                        if (voiced) { heardVoice = true; silenceMs = 0 } else silenceMs += n / 32
                        atMs += n / 32
                        if (onPcm != null && ((heardVoice && silenceMs >= 900) || (!heardVoice && atMs >= 8000))) break
                    }
                }
                output.toByteArray()
            } finally { if (generation == captureGeneration.get()) capturing = false; runCatching { r.stop() }; echo?.release(); r.release(); if (recorder === r) { recorder = null; capturing = false }; if (onEnd != null) Handler(Looper.getMainLooper()).post { if (!closed && generation == captureGeneration.get()) onEnd() } }
        }
    }
    suspend fun finish(): ByteArray {
        capturing = false
        val pcm = capture?.await() ?: error("No recording."); capture = null
        require(pcm.size >= 3200) { "Recording was too short. Tap Talk and try again." }
        return InterpretMedia.wav(pcm)
    }
    fun endCapture() { capturing = false }
    fun cancelCapture() { captureGeneration.incrementAndGet(); capturing = false; capture?.cancel(); capture = null }
    fun play(bytes: ByteArray, completed: () -> Unit = {}) {
        stopPlayback()
        acquireFocus()
        val generation = ++playbackGeneration
        val file = File.createTempFile("interpret-speech-", ".audio", context.cacheDir); audioFile = file; file.writeBytes(bytes)
        val p = MediaPlayer(); player = p
        p.setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ASSISTANCE_ACCESSIBILITY).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
        p.setDataSource(file.absolutePath)
        p.setOnCompletionListener { if (!closed && generation == playbackGeneration && player === p) { stopPlayback(); completed() } }
        p.setOnErrorListener { _, _, _ -> if (!closed && generation == playbackGeneration && player === p) { stopPlayback(); changed("Speech could not play. The text is still available."); completed() }; true }
        p.setOnPreparedListener { if (!closed && generation == playbackGeneration && player === it) it.start() }
        p.prepareAsync()
    }
    fun pausePlayback() { player?.takeIf { it.isPlaying }?.pause() }
    fun resumePlayback() { runCatching { player?.start() } }
    fun releaseFocus() { focusGeneration++; focus?.let { manager.abandonAudioFocusRequest(it) }; focus = null }
    fun stopPlayback() { playbackGeneration++; focusGeneration++; player?.release(); player = null; audioFile?.delete(); audioFile = null; focus?.let { manager.abandonAudioFocusRequest(it) }; focus = null }
    fun close() { closed = true; cancelCapture(); stopPlayback(); manager.unregisterAudioDeviceCallback(devices) }
}
