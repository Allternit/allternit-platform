package com.allternit.feature.shell

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.DitherStage
import com.allternit.core.design.DotField
import com.allternit.core.design.DotFieldMode
import com.allternit.feature.chat.AttachmentUploadState
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

/** Photos, camera shots and sketches show as thumbnails; files and GitHub links stay text pills. */
internal val ComposerAttachment.isImage: Boolean
    get() = kind == "photo" || kind == "camera" || (kind != "artifact" && mediaType?.startsWith("image/") == true)

/**
 * The staged pictures above the editor: 56 dp thumbnails. While a picture uploads it plays the H1 halftone reveal
 * (no byte progress, so level 0); when it lands the same field wipes to the sharp picture. A failed upload dims the
 * picture and shows a retry glyph; the whole thumbnail is the retry target. Pending (no early upload) is the plain picture.
 */
@Composable
internal fun AttachmentThumbStrip(
    items: List<ComposerAttachment>,
    uploads: Map<String, AttachmentUploadState>,
    onRemove: (ComposerAttachment) -> Unit,
    onRetry: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier.horizontalScroll(rememberScrollState()).padding(start = 16.dp, end = 16.dp, top = 12.dp, bottom = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        items.forEach { a -> androidx.compose.runtime.key(a.id) { Thumb(a, uploads[a.id], onRemove = { onRemove(a) }, onRetry = { onRetry(a.id) }) } }
    }
}

@Composable
private fun Thumb(a: ComposerAttachment, state: AttachmentUploadState?, onRemove: () -> Unit, onRetry: () -> Unit) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    var bitmap by remember(a.id) { mutableStateOf<Bitmap?>(null) }
    LaunchedEffect(a.id) {
        bitmap = withContext(Dispatchers.IO) {
            runCatching {
                if (a.bytes != null) decodeSampled(a.bytes.size, { BitmapFactory.decodeByteArray(a.bytes, 0, a.bytes.size, it) })
                else a.uri?.let { u ->
                    val uri = android.net.Uri.parse(u)
                    decodeSampled(0, { opts -> context.contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, opts) } })
                }
            }.getOrNull()
        }
    }
    val failed = state as? AttachmentUploadState.Failed
    val shape = RoundedCornerShape(8.dp)
    val label = when (state) {
        is AttachmentUploadState.Failed -> "Upload failed, ${a.name}. Tap to retry."
        AttachmentUploadState.Uploading -> "Uploading ${a.name}"
        is AttachmentUploadState.Uploaded -> "${a.name}, uploaded"
        else -> a.name
    }
    Box(Modifier.size(56.dp)) {
        Box(
            Modifier.fillMaxSize().clip(shape).background(c.fillNeutral).border(BorderStroke(1.dp, c.borderSubtle), shape)
                .then(if (failed != null) Modifier.clickable(role = Role.Button, onClick = onRetry) else Modifier)
                .semantics { contentDescription = label },
        ) {
            val bmp = bitmap
            if (bmp != null) when (state) {
                AttachmentUploadState.Uploading -> DotField(DotFieldMode.Halftone(bmp, fraction = null), Modifier.fillMaxSize())
                is AttachmentUploadState.Uploaded -> DotField(DotFieldMode.Halftone(bmp, fraction = null, stage = DitherStage.Saving), Modifier.fillMaxSize())
                is AttachmentUploadState.Failed -> {
                    Image(bmp.asImageBitmap(), null, Modifier.fillMaxSize().alpha(0.45f), contentScale = ContentScale.Crop)
                    Box(Modifier.align(Alignment.Center).size(28.dp).clip(CircleShape).background(Color.Black.copy(alpha = 0.7f)), contentAlignment = Alignment.Center) {
                        Icon(painterResource(com.allternit.core.design.R.drawable.ph_arrow_clockwise), contentDescription = null, tint = Color.White, modifier = Modifier.size(16.dp))
                    }
                }
                else -> Image(bmp.asImageBitmap(), null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
            }
        }
        Box(
            Modifier.align(Alignment.TopEnd).size(30.dp).clickable(role = Role.Button, onClick = onRemove)
                .semantics { contentDescription = "Remove ${a.name}" },
            contentAlignment = Alignment.Center,
        ) {
            Box(Modifier.size(18.dp).clip(CircleShape).background(Color.Black.copy(alpha = 0.6f)), contentAlignment = Alignment.Center) {
                Icon(painterResource(com.allternit.core.design.R.drawable.ph_x), contentDescription = null, tint = Color.White, modifier = Modifier.size(10.dp))
            }
        }
    }
}

private const val THUMB_PX = 256

/** Reads the bounds, then decodes with inSampleSize so the longest side stays at or above [THUMB_PX] (ArtifactCardPreview.thumbnail). */
private fun decodeSampled(@Suppress("UNUSED_PARAMETER") size: Int, decode: (BitmapFactory.Options) -> Bitmap?): Bitmap? {
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    decode(bounds)
    var sample = 1
    while (maxOf(bounds.outWidth, bounds.outHeight) / (sample * 2) >= THUMB_PX) sample *= 2
    return decode(BitmapFactory.Options().apply { inSampleSize = sample })
}
