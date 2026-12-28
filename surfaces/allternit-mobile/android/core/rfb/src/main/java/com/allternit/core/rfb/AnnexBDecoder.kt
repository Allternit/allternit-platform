package com.allternit.core.rfb

import android.media.MediaCodec
import android.media.MediaFormat
import android.os.Build
import android.view.Surface

/**
 * H.264 Annex-B access units to a Surface (SPS and PPS in-band on every keyframe): a linked phone's live view and a Mac's
 * live screen. [desktop] is for the Mac's screen: large keyframes, the least delay, and a broken decoder is opened again at
 * the next keyframe.
 */
class AnnexBDecoder(private val desktop: Boolean = false) {
    private var codec: MediaCodec? = null
    private var surface: Surface? = null
    private var size: Pair<Int, Int>? = null
    private var needsKeyframe = true
    private var owed = 0
    private var fedAt = 0L

    /** A picture was drawn since the last [config], [surface] or [release]. */
    @Volatile var shown = false
        private set

    /** A picture is still inside the decoder: call [drain] soon. A decoder that never gives it back is not waited for. */
    val pending: Boolean
        @Synchronized get() = codec != null && owed > 0 && System.nanoTime() - fedAt < 500_000_000L

    @Synchronized fun surface(s: Surface?) { surface = s; rebuild() }
    @Synchronized fun config(w: Int, h: Int) { size = w to h; rebuild() }

    private fun rebuild() {
        release()
        val s = surface ?: return
        val (w, h) = size ?: return
        var c: MediaCodec? = null
        try {
            c = MediaCodec.createDecoderByType("video/avc")
            val format = MediaFormat.createVideoFormat("video/avc", w, h)
            if (desktop) {
                // The default input buffer can be smaller than a keyframe of a large display.
                format.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, (w * h / 2).coerceIn(1 shl 20, 8 shl 20))
                if (Build.VERSION.SDK_INT >= 30) format.setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
            }
            c.configure(format, s, null, 0)
            c.start()
            codec = c
        } catch (e: Exception) {
            runCatching { c?.release() }
            codec = null
        }
    }

    /** False when the unit was not taken: nothing after it decodes until the next keyframe. */
    @Synchronized fun feed(data: ByteArray, offset: Int = 0, keyframe: Boolean = true): Boolean {
        if (desktop && keyframe && codec == null) rebuild()
        val c = codec ?: return false
        if (needsKeyframe && !keyframe) return false
        return try {
            var i = c.dequeueInputBuffer(WAIT_US)
            var tries = if (desktop) 9 else 0
            while (i < 0 && tries-- > 0) {
                drain(c)
                i = c.dequeueInputBuffer(WAIT_US)
            }
            val length = data.size - offset
            val b = if (i >= 0) c.getInputBuffer(i) else null
            val fits = b != null && length <= b.capacity()
            if (b != null && fits) {
                b.clear(); b.put(data, offset, length)
                fedAt = System.nanoTime()
                c.queueInputBuffer(i, 0, length, fedAt / 1000, 0)
                owed += 1
                needsKeyframe = false
            } else if (i >= 0) {
                c.queueInputBuffer(i, 0, 0, 0, 0)
            }
            drain(c)
            fits
        } catch (e: Exception) {
            // A dropped access unit; the next keyframe recovers.
            if (desktop) release()
            false
        }
    }

    /** Draws what the decoder has finished. */
    @Synchronized fun drain() {
        val c = codec ?: return
        try { drain(c) } catch (e: Exception) { if (desktop) release() }
    }

    private fun drain(c: MediaCodec) {
        val info = MediaCodec.BufferInfo()
        while (true) {
            val o = c.dequeueOutputBuffer(info, 0)
            if (o == MediaCodec.INFO_TRY_AGAIN_LATER) return
            if (o < 0) continue // the format changed
            c.releaseOutputBuffer(o, true)
            owed = maxOf(0, owed - 1)
            shown = true
        }
    }

    @Synchronized fun release() {
        runCatching { codec?.stop() }
        runCatching { codec?.release() }
        codec = null
        needsKeyframe = true
        owed = 0
        shown = false
    }

    private companion object {
        const val WAIT_US = 5_000L
    }
}
