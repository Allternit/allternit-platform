package com.allternit.feature.shell.look

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.ColorSpace
import android.graphics.ImageDecoder
import android.graphics.Matrix
import android.graphics.Paint
import android.graphics.Rect
import android.media.ExifInterface
import android.net.Uri
import android.os.Build
import android.provider.OpenableColumns
import java.io.ByteArrayOutputStream
import kotlin.math.ceil
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** A picked photo, shrunk to the limits as a new JPEG, with its measured tone. */
internal class PreparedPhoto(val jpeg: ByteArray, val w: Int, val h: Int, val tone: LookTone)

/** Shrinking a picked photo, and making the one copy the wallpaper draws. */
internal object LookImages {
    /**
     * Resize to the photo limits as a new JPEG. Drawing it again drops location and camera data.
     * Throws with words for the person.
     */
    suspend fun prepare(context: Context, uri: Uri): PreparedPhoto = withContext(Dispatchers.IO) {
        val source = try {
            decode(context, uri)
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            null
        } ?: error("This photo could not be opened. Try a JPEG or PNG.")
        val small = resized(source, 48, 30)
        val pixels = IntArray(48 * 30).also { small.getPixels(it, 0, 48, 0, 0, 48, 30) }
        val tone = LookTones.ofPixels(pixels)
        var edge = LookLimits.PHOTO_EDGE
        while (edge >= 640) {
            val scale = min(1.0, edge.toDouble() / max(source.width, source.height))
            val copy = resized(source, max(1, (source.width * scale).roundToInt()), max(1, (source.height * scale).roundToInt()))
            for (quality in intArrayOf(88, 78, 66)) {
                val out = ByteArrayOutputStream()
                if (copy.compress(Bitmap.CompressFormat.JPEG, quality, out) && out.size() <= LookLimits.PHOTO_BYTES) {
                    return@withContext PreparedPhoto(out.toByteArray(), copy.width, copy.height, tone)
                }
            }
            edge = (edge * 0.75).roundToInt()
        }
        error("This photo could not be made small enough. Try another one.")
    }

    /** The picked file's name, for the photo list. */
    suspend fun name(context: Context, uri: Uri): String = withContext(Dispatchers.IO) {
        runCatching {
            context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { if (it.moveToFirst()) it.getString(0) else null }
        }.getOrNull().orEmpty()
    }

    /** The photo upright, at most about twice the stored size. */
    private fun decode(context: Context, uri: Uri): Bitmap? {
        val resolver = context.contentResolver
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            return ImageDecoder.decodeBitmap(ImageDecoder.createSource(resolver, uri)) { decoder, info, _ ->
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
                decoder.setTargetColorSpace(ColorSpace.get(ColorSpace.Named.SRGB))
                val edge = max(info.size.width, info.size.height)
                if (edge > LookLimits.PHOTO_EDGE) {
                    val k = LookLimits.PHOTO_EDGE.toDouble() / edge
                    decoder.setTargetSize(max(1, (info.size.width * k).roundToInt()), max(1, (info.size.height * k).roundToInt()))
                }
            }
        }
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        resolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, bounds) }
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
        val options = BitmapFactory.Options().apply { inSampleSize = sample(max(bounds.outWidth, bounds.outHeight), LookLimits.PHOTO_EDGE) }
        val raw = resolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, options) } ?: return null
        val orientation = resolver.openInputStream(uri)?.use {
            ExifInterface(it).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL)
        }
        val turn = Matrix()
        when (orientation) {
            ExifInterface.ORIENTATION_FLIP_HORIZONTAL -> turn.postScale(-1f, 1f)
            ExifInterface.ORIENTATION_ROTATE_180 -> turn.postRotate(180f)
            ExifInterface.ORIENTATION_FLIP_VERTICAL -> turn.postScale(1f, -1f)
            ExifInterface.ORIENTATION_TRANSPOSE -> { turn.postRotate(90f); turn.postScale(-1f, 1f) }
            ExifInterface.ORIENTATION_ROTATE_90 -> turn.postRotate(90f)
            ExifInterface.ORIENTATION_TRANSVERSE -> { turn.postRotate(270f); turn.postScale(-1f, 1f) }
            ExifInterface.ORIENTATION_ROTATE_270 -> turn.postRotate(270f)
            else -> return raw
        }
        return Bitmap.createBitmap(raw, 0, 0, raw.width, raw.height, turn, true)
    }

    /** The largest power of two that keeps [size] at least [wanted]. */
    private fun sample(size: Int, wanted: Int): Int {
        var n = 1
        while (size / (n * 2) >= wanted) n *= 2
        return n
    }

    /** A new opaque copy at this size. Halved step by step, so a large shrink stays smooth. */
    private fun resized(source: Bitmap, w: Int, h: Int): Bitmap {
        var from = source
        while (from.width >= w * 2 && from.height >= h * 2) from = drawn(from, max(w, from.width / 2), max(h, from.height / 2))
        return drawn(from, w, h)
    }

    private fun drawn(source: Bitmap, w: Int, h: Int): Bitmap {
        val copy = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
        Canvas(copy).apply {
            // JPEG has no transparency; without this a clear PNG turns black.
            drawColor(Color.WHITE)
            drawBitmap(source, null, Rect(0, 0, w, h), Paint(Paint.FILTER_BITMAP_FLAG))
        }
        return copy
    }

    /** A stored photo, no larger than it takes to cover a screen of [screenW] x [screenH] pixels. */
    suspend fun open(jpeg: ByteArray, screenW: Int, screenH: Int): Bitmap? = withContext(Dispatchers.Default) {
        runCatching {
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeByteArray(jpeg, 0, jpeg.size, bounds)
            if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return@runCatching null
            val options = BitmapFactory.Options().apply {
                inSampleSize = min(sample(bounds.outWidth, max(1, screenW)), sample(bounds.outHeight, max(1, screenH)))
            }
            BitmapFactory.decodeByteArray(jpeg, 0, jpeg.size, options)
        }.getOrNull()
    }

    /**
     * The photo already blurred, so nothing blurs while it is on screen: live blur needs Android 12
     * (API 31) and this app runs from API 26. [radius] is a CSS-style blur radius in the photo's pixels.
     */
    suspend fun blurred(photo: Bitmap, radius: Double): Bitmap = withContext(Dispatchers.Default) {
        if (radius < 0.5) return@withContext photo
        // A blurred photo has no fine detail, so a small copy scaled up looks the same.
        val shrink = max(1.0, ceil(radius / 6))
        val w = max(1, (photo.width / shrink).roundToInt())
        val h = max(1, (photo.height / shrink).roundToInt())
        val copy = resized(photo, w, h)
        val pixels = IntArray(w * h)
        copy.getPixels(pixels, 0, w, 0, 0, w, h)
        LookBlur.blur(pixels, w, h, max(1, (radius / shrink).roundToInt()))
        copy.setPixels(pixels, 0, w, 0, 0, w, h)
        copy
    }
}

/** Three box passes each way: very close to a gaussian blur whose sigma is [radius]. Opaque pixels only. */
internal object LookBlur {
    fun blur(pixels: IntArray, w: Int, h: Int, radius: Int) {
        if (radius < 1 || w < 1 || h < 1) return
        val line = IntArray(max(w, h))
        repeat(3) {
            for (y in 0 until h) pass(pixels, line, y * w, 1, w, radius)
            for (x in 0 until w) pass(pixels, line, x, w, h, radius)
        }
    }

    /** One line of [count] pixels, [step] apart. The edge pixels repeat outward, so no dark border appears. */
    private fun pass(pixels: IntArray, line: IntArray, start: Int, step: Int, count: Int, radius: Int) {
        for (i in 0 until count) line[i] = pixels[start + i * step]
        var r = 0
        var g = 0
        var b = 0
        for (i in -radius..radius) {
            val c = line[i.coerceIn(0, count - 1)]
            r += (c shr 16) and 0xFF; g += (c shr 8) and 0xFF; b += c and 0xFF
        }
        val size = radius * 2 + 1
        for (i in 0 until count) {
            pixels[start + i * step] = (0xFF shl 24) or ((r / size) shl 16) or ((g / size) shl 8) or (b / size)
            val next = line[min(count - 1, i + radius + 1)]
            val last = line[max(0, i - radius)]
            r += ((next shr 16) and 0xFF) - ((last shr 16) and 0xFF)
            g += ((next shr 8) and 0xFF) - ((last shr 8) and 0xFF)
            b += (next and 0xFF) - (last and 0xFF)
        }
    }
}
