package com.allternit.feature.chat

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Matrix
import android.media.ExifInterface
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream

/**
 * Photos on a no-computer turn (M7; iOS PersonChatClient photo parts). Nothing uploads: each photo is shrunk on the
 * phone and rides the `/v1/chat/completions` user message as an `image_url` data URL part.
 */
internal object PersonPhotos {
    const val MAX_PHOTOS = 4
    const val MAX_EDGE = 1568
    private const val QUALITY = 80
    /** Each encoded photo stays under this, so four fit one request. */
    private const val MAX_BYTES = 1_500_000

    fun isImage(mediaType: String?): Boolean = mediaType?.lowercase()?.startsWith("image/") == true

    /** The `data:image/jpeg;base64,…` URL for [bytes] (long edge at most 1568 px, JPEG 80, under ~1.5 MB), or null if it is not a readable picture. */
    fun dataUrl(bytes: ByteArray): String? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        if (bounds.outWidth <= 0 || bounds.outHeight <= 0) return null
        var sample = 1
        while (maxOf(bounds.outWidth, bounds.outHeight) / (sample * 2) >= MAX_EDGE) sample *= 2
        val decoded = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample }) ?: return null
        var bmp = upright(decoded, bytes)
        var edge = maxOf(bmp.width, bmp.height)
        if (edge > MAX_EDGE) bmp = scaled(bmp, MAX_EDGE.toFloat() / edge)
        var quality = QUALITY
        var out = jpeg(bmp, quality)
        // Still too big (a busy picture): lower the quality, then the size, until it fits.
        while (out.size > MAX_BYTES) {
            if (quality > 55) quality -= 10 else {
                edge = maxOf(bmp.width, bmp.height)
                if (edge < 400) break
                bmp = scaled(bmp, 0.75f)
            }
            out = jpeg(bmp, quality)
        }
        return "data:image/jpeg;base64," + android.util.Base64.encodeToString(out, android.util.Base64.NO_WRAP)
    }

    private fun jpeg(bmp: Bitmap, quality: Int): ByteArray = ByteArrayOutputStream().also { bmp.compress(Bitmap.CompressFormat.JPEG, quality, it) }.toByteArray()

    private fun scaled(bmp: Bitmap, f: Float): Bitmap =
        Bitmap.createScaledBitmap(bmp, maxOf(1, (bmp.width * f).toInt()), maxOf(1, (bmp.height * f).toInt()), true)

    /** Re-encoding drops EXIF, so turn the pixels the way the camera said first. */
    private fun upright(bmp: Bitmap, bytes: ByteArray): Bitmap {
        val orientation = runCatching { ExifInterface(ByteArrayInputStream(bytes)).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL) }
            .getOrDefault(ExifInterface.ORIENTATION_NORMAL)
        val m = Matrix()
        when (orientation) {
            ExifInterface.ORIENTATION_ROTATE_90 -> m.postRotate(90f)
            ExifInterface.ORIENTATION_ROTATE_180 -> m.postRotate(180f)
            ExifInterface.ORIENTATION_ROTATE_270 -> m.postRotate(270f)
            ExifInterface.ORIENTATION_FLIP_HORIZONTAL -> m.postScale(-1f, 1f)
            ExifInterface.ORIENTATION_FLIP_VERTICAL -> m.postScale(1f, -1f)
            else -> return bmp
        }
        return Bitmap.createBitmap(bmp, 0, 0, bmp.width, bmp.height, m, true)
    }
}
