package com.allternit.feature.shell.interpret

import android.media.*
import kotlinx.coroutines.*
import kotlinx.coroutines.channels.Channel
import java.nio.ByteOrder
import java.util.concurrent.atomic.AtomicBoolean

/** Ordered MP3 frames -> one MediaCodec -> one AudioTrack, or RIFF PCM16 -> one AudioTrack.
 * No per-chunk MediaPlayer instances and no guessed sample rate. Unsupported formats recover saved audio.
 */
internal class InterpretStreaming(
    private val scope: CoroutineScope,
    private val lane: kotlinx.coroutines.sync.Mutex,
    private val focus: () -> Unit,
    private val failed: () -> Unit,
    private val completed: () -> Unit,
) {
    private val packets = Channel<ByteArray>(16)
    private var expected = 0
    private var writtenFrames = 0L
    private var total = 0
    private val hashes = linkedMapOf<Int, List<Byte>>()
    private var mime: String? = null
    private val stopped = AtomicBoolean(false)
    private val paused = AtomicBoolean(false)
    @Volatile private var track: AudioTrack? = null
    private var job: Job? = null
    var accepted = false; private set
    fun append(seq: Int, type: String, bytes: ByteArray): Boolean {
        if (stopped.get()) return false
        val hash = java.security.MessageDigest.getInstance("SHA-256").digest(bytes).toList()
        if (seq < expected) {
            if (hashes[seq] == hash) return true
            stop(); failed(); return false
        }
        if (seq != expected || seq >= 16384 || bytes.isEmpty() || bytes.size > 65536 || total + bytes.size > 16777216 || type !in setOf("audio/mpeg", "audio/wav") || (mime != null && mime != type)) { stop(); failed(); return false }
        hashes[seq] = hash; if (hashes.size > 64) hashes.remove(hashes.keys.first())
        expected++; total += bytes.size; mime = type
        if (!packets.trySend(bytes).isSuccess) { stop(); failed(); return false }
        accepted = true
        if (job == null) job = scope.launch(Dispatchers.IO) {
            lane.lock()
            try { if (!stopped.get()) { withContext(Dispatchers.Main) { focus() }; decode(type); withContext(Dispatchers.Main) { completed() } } }
            catch (e: CancellationException) { throw e }
            catch (_: Exception) { withContext(Dispatchers.Main) { failed() } }
            finally { track?.release(); track = null; lane.unlock() }
        }
        return true
    }
    fun finish() { packets.close() }
    fun pause() { paused.set(true); runCatching { track?.pause() } }
    fun resume() { paused.set(false); runCatching { track?.play() } }
    fun stop() { stopped.set(true); packets.cancel(); job?.cancel(); runCatching { track?.pause(); track?.flush() } }
    private suspend fun write(bytes: ByteArray) {
        var offset = 0
        while (offset < bytes.size && !stopped.get()) {
            currentCoroutineContext().ensureActive()
            if (paused.get()) { delay(10); continue }
            val n = track!!.write(bytes, offset, bytes.size - offset, AudioTrack.WRITE_NON_BLOCKING)
            require(n >= 0) { "Audio output unavailable" }
            if (n == 0) delay(5) else { offset += n; writtenFrames += n / (track!!.channelCount * 2) }
        }
    }
    private fun open(rate: Int, channels: Int) {
        require(rate in 8000..192000 && channels in 1..2)
        val mask = if (channels == 1) AudioFormat.CHANNEL_OUT_MONO else AudioFormat.CHANNEL_OUT_STEREO
        val size = AudioTrack.getMinBufferSize(rate, mask, AudioFormat.ENCODING_PCM_16BIT)
        require(size > 0)
        track = AudioTrack.Builder().setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_ASSISTANCE_ACCESSIBILITY).setContentType(AudioAttributes.CONTENT_TYPE_SPEECH).build())
            .setAudioFormat(AudioFormat.Builder().setSampleRate(rate).setChannelMask(mask).setEncoding(AudioFormat.ENCODING_PCM_16BIT).build())
            .setBufferSizeInBytes(maxOf(size, rate * channels / 5)).setTransferMode(AudioTrack.MODE_STREAM).build().also { require(it.state == AudioTrack.STATE_INITIALIZED); if (!paused.get()) it.play() }
    }
    private suspend fun drainTail() {
        var deadline = android.os.SystemClock.elapsedRealtime() + 10000
        while (!stopped.get()) {
            currentCoroutineContext().ensureActive()
            if (paused.get()) { deadline = android.os.SystemClock.elapsedRealtime() + 10000; delay(20); continue }
            val played = (track?.playbackHeadPosition?.toLong() ?: return) and 0xffffffffL
            if (played >= writtenFrames) return
            require(android.os.SystemClock.elapsedRealtime() < deadline) { "Audio output stalled" }
            delay(10)
        }
    }
    private suspend fun decode(type: String) {
        if (type == "audio/wav") { wav(); drainTail(); return }
        mp3(); drainTail()
    }
    private suspend fun wav() {
        var buffer = ByteArray(0); var header = false; var remaining = Long.MAX_VALUE
        for (packet in packets) {
            buffer += packet
            if (!header) {
                require(buffer.size <= 131072)
                if (buffer.size < 12) continue
                require(String(buffer, 0, 4, Charsets.US_ASCII) == "RIFF" && String(buffer, 8, 4, Charsets.US_ASCII) == "WAVE")
                var offset = 12; var rate = 0; var channels = 0; var found = false
                while (offset + 8 <= buffer.size) {
                    val id = String(buffer, offset, 4, Charsets.US_ASCII)
                    val size = java.nio.ByteBuffer.wrap(buffer, offset + 4, 4).order(ByteOrder.LITTLE_ENDIAN).int.toLong() and 0xffffffffL
                    if (id == "data") {
                        require(rate > 0 && channels > 0); open(rate, channels)
                        remaining = size; buffer = buffer.copyOfRange(offset + 8, buffer.size); header = true; found = true; break
                    }
                    require(size <= 65536)
                    if (offset + 8L + size > buffer.size) break
                    if (id == "fmt ") {
                        require(size >= 16)
                        val fmt = java.nio.ByteBuffer.wrap(buffer, offset + 8, size.toInt()).order(ByteOrder.LITTLE_ENDIAN)
                        require(fmt.short.toInt() == 1); channels = fmt.short.toInt(); rate = fmt.int
                        fmt.int; val alignment = fmt.short.toInt(); require(fmt.short.toInt() == 16 && alignment == channels * 2)
                    }
                    offset += 8 + size.toInt() + (size.toInt() and 1)
                }
                if (!found) continue
            }
            val n = minOf(buffer.size.toLong(), remaining).toInt()
            // AudioTrack accepts complete PCM16 samples. Keep a partial sample for the next packet.
            val aligned = n - n % (track!!.channelCount * 2)
            if (aligned > 0) { write(buffer.copyOfRange(0, aligned)); remaining -= aligned; buffer = buffer.copyOfRange(aligned, buffer.size) }
            require(buffer.size <= 65536)
        }
        require(header && buffer.isEmpty() && remaining == 0L) { "Truncated WAV stream" }
    }
    private suspend fun mp3() {
        var bytes = ByteArray(0); var decoder: MediaCodec? = null; var rate = 0; var channels = 0; var first = true
        val info = MediaCodec.BufferInfo()
        suspend fun drain(end: Boolean = false) {
            val d = decoder ?: return
            val deadline = android.os.SystemClock.elapsedRealtime() + 10000
            while (!stopped.get()) {
                currentCoroutineContext().ensureActive()
                val index = d.dequeueOutputBuffer(info, if (end) 1000 else 0)
                if (index == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                    val f = d.outputFormat
                    require(!f.containsKey(MediaFormat.KEY_PCM_ENCODING) || f.getInteger(MediaFormat.KEY_PCM_ENCODING) == AudioFormat.ENCODING_PCM_16BIT)
                    if (track == null) open(f.getInteger(MediaFormat.KEY_SAMPLE_RATE), f.getInteger(MediaFormat.KEY_CHANNEL_COUNT))
                } else if (index >= 0) {
                    val out = d.getOutputBuffer(index)!!; out.position(info.offset); out.limit(info.offset + info.size)
                    val pcm = ByteArray(info.size); out.get(pcm); if (pcm.isNotEmpty()) write(pcm)
                    val done = info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0; d.releaseOutputBuffer(index, false)
                    if (done) return
                } else if (!end) return
                if (android.os.SystemClock.elapsedRealtime() > deadline) error("Decoder timed out")
            }
        }
        suspend fun input(frame: ByteArray?, at: Long) {
            val d = decoder!!; val deadline = android.os.SystemClock.elapsedRealtime() + 10000
            while (!stopped.get()) {
                currentCoroutineContext().ensureActive()
                val index = d.dequeueInputBuffer(1000)
                if (index >= 0) { val buf = d.getInputBuffer(index)!!; require(frame == null || frame.size <= buf.capacity()); if (frame != null) buf.put(frame)
                    d.queueInputBuffer(index, 0, frame?.size ?: 0, at, if (frame == null) MediaCodec.BUFFER_FLAG_END_OF_STREAM else 0); return }
                drain(); if (android.os.SystemClock.elapsedRealtime() > deadline) error("Decoder backpressure")
            }
        }
        var timeUs = 0L
        try {
            for (packet in packets) {
                bytes += packet; require(bytes.size <= 131072)
                if (first && bytes.size >= 10) {
                    if (String(bytes, 0, 3, Charsets.US_ASCII) == "ID3") {
                        val size = (6..9).fold(0) { acc, i -> require((bytes[i].toInt() and 128) == 0); (acc shl 7) or (bytes[i].toInt() and 127) } + 10
                        require(size <= 65536); if (bytes.size < size) continue
                        bytes = bytes.copyOfRange(size, bytes.size)
                    }; first = false
                }
                while (!first && bytes.size >= 4) {
                    val h = java.nio.ByteBuffer.wrap(bytes, 0, 4).int
                    require(h ushr 21 == 0x7ff)
                    val version = (h ushr 19) and 3; val layer = (h ushr 17) and 3; val br = (h ushr 12) and 15; val sr = (h ushr 10) and 3
                    require(version != 1 && layer == 1 && br in 1..14 && sr < 3)
                    val sampleRate = intArrayOf(44100, 48000, 32000)[sr] / when(version) { 3 -> 1; 2 -> 2; else -> 4 }
                    val channelCount = if (((h ushr 6) and 3) == 3) 1 else 2
                    val bitrate = (if (version == 3) intArrayOf(0,32,40,48,56,64,80,96,112,128,160,192,224,256,320) else intArrayOf(0,8,16,24,32,40,48,56,64,80,96,112,128,144,160))[br] * 1000
                    val length = (if (version == 3) 144 else 72) * bitrate / sampleRate + ((h ushr 9) and 1)
                    if (bytes.size < length) break
                    if (decoder == null) { rate = sampleRate; channels = channelCount; decoder = MediaCodec.createDecoderByType("audio/mpeg").also { it.configure(MediaFormat.createAudioFormat("audio/mpeg", rate, channels), null, null, 0); it.start() } }
                    require(rate == sampleRate && channels == channelCount)
                    input(bytes.copyOfRange(0, length), timeUs); timeUs += (if (version == 3) 1152L else 576L) * 1000000 / rate
                    bytes = bytes.copyOfRange(length, bytes.size); drain()
                }
            }
            require(bytes.isEmpty() && decoder != null)
            input(null, timeUs); drain(true)
        } finally { runCatching { decoder?.stop() }; decoder?.release() }
    }
}
