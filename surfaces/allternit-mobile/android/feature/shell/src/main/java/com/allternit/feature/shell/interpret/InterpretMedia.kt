package com.allternit.feature.shell.interpret

import android.content.Context
import android.net.Uri
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.media.*
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.ensureActive
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer
import java.nio.ByteOrder
import kotlin.coroutines.coroutineContext

internal object InterpretMedia {
    fun wav(pcm: ByteArray): ByteArray {
        val b = ByteBuffer.allocate(44 + pcm.size).order(ByteOrder.LITTLE_ENDIAN)
        b.put("RIFF".toByteArray()).putInt(36 + pcm.size).put("WAVEfmt ".toByteArray()).putInt(16)
            .putShort(1).putShort(1).putInt(16000).putInt(32000).putShort(2).putShort(16)
            .put("data".toByteArray()).putInt(pcm.size).put(pcm)
        return b.array()
    }
    private fun jpeg(bitmap: Bitmap): ByteArray {
        val scale = minOf(1.0, 2048.0 / maxOf(bitmap.width, bitmap.height))
        val resized = Bitmap.createScaledBitmap(bitmap, maxOf(1, (bitmap.width * scale).toInt()), maxOf(1, (bitmap.height * scale).toInt()), true)
        val bytes = ByteArrayOutputStream().also { resized.compress(Bitmap.CompressFormat.JPEG, 88, it) }.toByteArray()
        if (resized !== bitmap) resized.recycle()
        require(bytes.size <= 10485760) { "media-too-large: Choose a smaller image." }
        return bytes
    }
    suspend fun context(context: Context, uri: Uri, language: String, api: InterpretService, frameLimit: Int, sessionId: String): JSONObject = withContext(Dispatchers.IO) {
        val derivativeTracking = InterpretUploadTracking(sessionId, InterpretUploadRole.Derivative)
        val resolver = context.contentResolver
        val mime = resolver.getType(uri).orEmpty()
        require(mime.startsWith("image/") || mime == "video/mp4" || mime == "video/webm" || mime == "application/pdf" || mime == "text/plain") { "media-invalid: Use an image, PDF, plain text, MP4 or WebM." }
        if (mime == "application/pdf" || mime == "text/plain") {
            val limit = if (mime == "application/pdf") 20971520 else 8000
            val data = resolver.openInputStream(uri)?.use { input ->
                val out = ByteArrayOutputStream(); val buffer = ByteArray(8192)
                while (true) { coroutineContext.ensureActive(); val n = input.read(buffer); if (n < 0) break; require(out.size() + n <= limit) { "media-too-large: Choose a smaller document." }; out.write(buffer, 0, n) }
                out.toByteArray()
            } ?: error("media-invalid: Cannot open document.")
            require(data.isNotEmpty()) { "media-invalid: Choose a nonempty document." }
            val pdf = mime == "application/pdf"
            return@withContext JSONObject().put("kind", if (pdf) "document" else "text")
                .put("fileId", api.upload(data, mime, if (pdf) "document.pdf" else "selected-text.txt"))
        }
        if (mime.startsWith("image/")) {
            // ImageDecoder (API 28+) applies orientation and samples before allocation.
            val original = resolver.openInputStream(uri)?.use { input ->
                val out = ByteArrayOutputStream(); val buffer = ByteArray(8192)
                while (true) { coroutineContext.ensureActive(); val n = input.read(buffer); if (n < 0) break; require(out.size() + n <= 10485760) { "media-too-large: Image exceeds 10 MiB." }; out.write(buffer, 0, n) }
                out.toByteArray()
            } ?: error("media-invalid: Cannot open image.")
            val bitmap = if (android.os.Build.VERSION.SDK_INT >= 28) {
                ImageDecoder.decodeBitmap(ImageDecoder.createSource(ByteBuffer.wrap(original))) { decoder, info, _ ->
                    val factor = minOf(1.0, 2048.0 / maxOf(info.size.width, info.size.height))
                    decoder.setTargetSize(maxOf(1, (info.size.width * factor).toInt()), maxOf(1, (info.size.height * factor).toInt()))
                    decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
                }
            } else {
                // API 26/27 use bounded BitmapFactory sampling and EXIF orientation.
                val opts = android.graphics.BitmapFactory.Options().apply { inJustDecodeBounds = true }
                original.inputStream().use { android.graphics.BitmapFactory.decodeStream(it, null, opts) }
                require(opts.outWidth > 0 && opts.outHeight > 0) { "media-invalid: Image cannot be read." }
                opts.inSampleSize = 1
                while (maxOf(opts.outWidth, opts.outHeight) / opts.inSampleSize > 2048) opts.inSampleSize *= 2
                opts.inJustDecodeBounds = false
                val decoded = original.inputStream().use { android.graphics.BitmapFactory.decodeStream(it, null, opts) } ?: error("media-invalid")
                val orientation = runCatching { android.media.ExifInterface(original.inputStream()).getAttributeInt(android.media.ExifInterface.TAG_ORIENTATION, 1) }.getOrDefault(1)
                val matrix = android.graphics.Matrix()
                when (orientation) { 2 -> matrix.setScale(-1f, 1f); 3 -> matrix.setRotate(180f); 4 -> matrix.setScale(1f, -1f); 5 -> { matrix.setRotate(90f); matrix.postScale(-1f, 1f) }; 6 -> matrix.setRotate(90f); 7 -> { matrix.setRotate(270f); matrix.postScale(-1f, 1f) }; 8 -> matrix.setRotate(270f) }
                val oriented = Bitmap.createBitmap(decoded, 0, 0, decoded.width, decoded.height, matrix, true)
                if (oriented !== decoded) decoded.recycle()
                oriented
            }
            val bytes = try { jpeg(bitmap) } finally { bitmap.recycle() }
            return@withContext JSONObject().put("kind", "image").put("fileId", api.upload(bytes, "image/jpeg", "interpret-photo.jpg"))
        }
        val retriever = MediaMetadataRetriever()
        try {
            retriever.setDataSource(context, uri)
            val duration = retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION)?.toLongOrNull() ?: error("media-invalid: Missing video duration.")
            require(duration in 1..120000) { "media-too-large: Choose a video of 120 seconds or less." }
            val source = resolver.openInputStream(uri)?.use { input ->
                val out = ByteArrayOutputStream(); val buffer = ByteArray(65536)
                while (true) { coroutineContext.ensureActive(); val n = input.read(buffer); if (n < 0) break; require(out.size() + n <= 104857600) { "media-too-large: Video exceeds 100 MiB." }; out.write(buffer, 0, n) }; out.toByteArray()
            } ?: error("media-invalid: Cannot open video.")
            val frames = JSONArray()
            require(frameLimit in 2..24) { "media-not-ready: Video needs beginning/end frame capacity. Choose a still image." }
            val count = minOf(frameLimit, maxOf(2, (duration / 5000 + 1).toInt()))
            for (i in 0 until count) {
                coroutineContext.ensureActive()
                val at = (duration - 1) * i / (count - 1)
                val frame = if (android.os.Build.VERSION.SDK_INT >= 27) retriever.getScaledFrameAtTime(at * 1000, MediaMetadataRetriever.OPTION_CLOSEST, 1280, 1280)
                    else retriever.getFrameAtTime(at * 1000, MediaMetadataRetriever.OPTION_CLOSEST)
                requireNotNull(frame) { "media-invalid: Cannot decode video frames." }
                val bytes = try { jpeg(frame) } finally { frame.recycle() }
                frames.put(JSONObject().put("fileId", api.upload(bytes, "image/jpeg", "frame-$at.jpg", tracking = derivativeTracking)).put("atMs", at))
            }
            val audio = if (retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_HAS_AUDIO) != "yes") JSONObject().put("state", "absent") else {
                val pcm = decodeAudio(context, uri)
                if (pcm == null) JSONObject().put("state", "unavailable") else JSONObject().put("state", "present")
                    .put("fileId", api.upload(wav(pcm), "audio/wav", "video-audio.wav", tracking = derivativeTracking))
                    .put("startMs", 0).put("durationMs", pcm.size / 32).put("language", language)
            }
            JSONObject().put("kind", "video").put("fileId", api.upload(source, mime, "interpret-video.${if (mime == "video/mp4") "mp4" else "webm"}"))
                .put("durationMs", duration).put("frames", frames).put("audio", audio)
        } finally { retriever.release() }
    }
    /** Decode with a wall-clock and output bound. Unsupported codecs explicitly retain frame-only coverage. */
    private suspend fun decodeAudio(context: Context, uri: Uri): ByteArray? {
        val extractor = MediaExtractor(); var codec: MediaCodec? = null
        try {
            extractor.setDataSource(context, uri, null)
            val track = (0 until extractor.trackCount).firstOrNull { extractor.getTrackFormat(it).getString(MediaFormat.KEY_MIME)?.startsWith("audio/") == true } ?: return null
            extractor.selectTrack(track)
            val format = extractor.getTrackFormat(track)
            val decoder = MediaCodec.createDecoderByType(format.getString(MediaFormat.KEY_MIME)!!); codec = decoder
            decoder.configure(format, null, null, 0); decoder.start()
            var inputDone = false; val info = MediaCodec.BufferInfo(); val output = ByteArrayOutputStream()
            val deadline = android.os.SystemClock.elapsedRealtime() + 30000
            var rate = format.getInteger(MediaFormat.KEY_SAMPLE_RATE); var channels = format.getInteger(MediaFormat.KEY_CHANNEL_COUNT)
            var sourceIndex = 0L; var nextSample = 0L
            while (android.os.SystemClock.elapsedRealtime() < deadline) {
                coroutineContext.ensureActive()
                if (!inputDone) {
                    val i = decoder.dequeueInputBuffer(1000)
                    if (i >= 0) { val buffer = decoder.getInputBuffer(i)!!; val n = extractor.readSampleData(buffer, 0)
                        if (n < 0) { decoder.queueInputBuffer(i, 0, 0, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM); inputDone = true }
                        else { decoder.queueInputBuffer(i, 0, n, extractor.sampleTime, 0); extractor.advance() }
                    }
                }
                val i = decoder.dequeueOutputBuffer(info, 1000)
                if (i == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                    val f = decoder.outputFormat; rate = f.getInteger(MediaFormat.KEY_SAMPLE_RATE); channels = f.getInteger(MediaFormat.KEY_CHANNEL_COUNT)
                    if (f.containsKey(MediaFormat.KEY_PCM_ENCODING) && f.getInteger(MediaFormat.KEY_PCM_ENCODING) != AudioFormat.ENCODING_PCM_16BIT) return null
                }
                if (i >= 0) {
                    val buffer = decoder.getOutputBuffer(i)!!.order(ByteOrder.LITTLE_ENDIAN); buffer.position(info.offset); buffer.limit(info.offset + info.size)
                    while (buffer.remaining() >= channels * 2) {
                        var sum = 0; repeat(channels) { sum += buffer.short.toInt() }
                        while (sourceIndex * 16000 >= nextSample * rate) {
                            val sample = sum / channels; output.write(sample and 255); output.write((sample shr 8) and 255); nextSample++
                            if (output.size() > 3840000) return null
                        }; sourceIndex++
                    }
                    val done = info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0; decoder.releaseOutputBuffer(i, false)
                    if (done) return output.toByteArray().takeIf { it.isNotEmpty() }
                }
            }
            return null
        } catch (e: kotlinx.coroutines.CancellationException) { throw e }
        catch (_: Exception) { return null }
        finally { runCatching { codec?.stop() }; codec?.release(); extractor.release() }
    }
}
