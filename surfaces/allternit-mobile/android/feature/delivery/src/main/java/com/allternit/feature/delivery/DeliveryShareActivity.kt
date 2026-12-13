package com.allternit.feature.delivery

import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import com.allternit.core.api.ApiResult
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.auth.AuthState
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.ThemeMode
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.ByteArrayOutputStream

/**
 * "Add delivery order" in Android's share sheet for an image (contract 13; iOS counterpart is AllternitShare, S16).
 * Offered only in effect to people who belong to a delivery workspace: the screen asks `GET /api/v2/delivery/workspaces`
 * and says so in plain words when there is none. The photo is resized to a 2000 px JPEG, uploaded (`POST /photos`),
 * read by `POST /intake` and opens the new DRAFT. Nothing is booked and nobody is texted from here.
 */
class DeliveryShareActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        AllternitAuth.start(applicationContext)
        val uri = imageUri(intent)
        setContent {
            AllternitTheme(themeMode = ThemeMode.Light) {
                AddDeliveryOrderScreen(uri, onFinish = { finish() }, onOpen = { url ->
                    startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).setPackage(packageName).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP))
                    finish()
                })
            }
        }
    }

    @Suppress("DEPRECATION")
    private fun imageUri(intent: Intent): Uri? =
        if (Build.VERSION.SDK_INT >= 33) intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri::class.java) else intent.getParcelableExtra(Intent.EXTRA_STREAM)

    companion object {
        /** The deep link to a delivery order's draft in the delivery app. */
        fun orderLink(orderId: String) = deliveryDraftLink(orderId)
    }
}

private sealed interface Phase {
    data object Loading : Phase
    data object NotMember : Phase
    data object NotAllowed : Phase
    data class Ready(val workspaces: List<DeliveryWorkspace>) : Phase
    data object Sending : Phase
    data class Done(val orderId: String?, val lowConfidence: Int, val duplicate: Boolean) : Phase
    data class Failed(val message: String) : Phase
}

@Composable
private fun AddDeliveryOrderScreen(uri: Uri?, onFinish: () -> Unit, onOpen: (String) -> Unit) {
    val context = androidx.compose.ui.platform.LocalContext.current
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    val auth by AllternitAuth.state.collectAsState()
    var phase by remember { mutableStateOf<Phase>(Phase.Loading) }
    var chosen by remember { mutableStateOf<DeliveryWorkspace?>(null) }
    LaunchedEffect(auth) {
        if (auth !is AuthState.SignedIn) return@LaunchedEffect
        phase = when (val r = DeliveryApi.workspaces()) {
            is ApiResult.Ok -> {
                val all = r.value
                val can = all.filter { it.canAddOrders }
                when {
                    all.isEmpty() -> Phase.NotMember
                    can.isEmpty() -> Phase.NotAllowed
                    else -> { chosen = can.singleOrNull(); Phase.Ready(can) }
                }
            }
            else -> Phase.Failed("Couldn't check your delivery workspace. Check the connection and try again.")
        }
    }
    fun send() {
        val ws = chosen ?: return
        val src = uri ?: return
        phase = Phase.Sending
        scope.launch {
            val jpeg = withContext(Dispatchers.IO) { resizedJpeg(context, src) }
            phase = if (jpeg == null) Phase.Failed("Couldn't read that photo.") else when (val r = withContext(Dispatchers.IO) { DeliveryApi.intake(ws.id, jpeg) }) {
                is IntakeOutcome.Draft -> Phase.Done(r.orderId, r.lowConfidence.size, false)
                is IntakeOutcome.Duplicate -> Phase.Done(r.orderId, 0, true)
                is IntakeOutcome.Failed -> Phase.Failed(r.message)
            }
        }
    }
    Box(Modifier.fillMaxSize().background(c.bgPrimary).padding(20.dp).testTag("delivery-share-root")) {
        Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            Text("Add delivery order")
            when {
                uri == null -> { Text("Share a photo of an order slip.", color = c.textSecondary); TextButton(onClick = onFinish) { Text("Close") } }
                auth !is AuthState.SignedIn -> {
                    Text("Open Allternit to sign in, then share again.", color = c.textSecondary)
                    TextButton(onClick = onFinish) { Text("Close") }
                }
                else -> when (val p = phase) {
                    Phase.Loading, Phase.Sending -> Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
                        Text(if (p == Phase.Sending) "Reading the order" else "Checking your workspace")
                    }
                    Phase.NotMember -> { Text("You're not in a delivery workspace, so there's nowhere to add this order.", color = c.textSecondary); TextButton(onClick = onFinish) { Text("Close") } }
                    Phase.NotAllowed -> { Text("Only owners and dispatchers can add orders.", color = c.textSecondary); TextButton(onClick = onFinish) { Text("Close") } }
                    is Phase.Ready -> {
                        Text("The photo is read into a draft order. Nothing is booked and nobody gets a text.", color = c.textSecondary)
                        if (p.workspaces.size > 1) {
                            p.workspaces.forEach { w ->
                                Row(
                                    Modifier.fillMaxWidth().background(if (chosen?.id == w.id) c.bgTertiary else c.bgPrimary, RoundedCornerShape(12.dp))
                                        .clickable { chosen = w }.padding(12.dp).testTag("delivery-ws-${w.id}"),
                                ) { Text(w.brandName.ifBlank { w.name }.ifBlank { "Workspace" }) }
                            }
                        }
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            TextButton(onClick = onFinish) { Text("Cancel") }
                            Button(enabled = chosen != null, onClick = { send() }, modifier = Modifier.testTag("delivery-share-send")) { Text("Add delivery order") }
                        }
                    }
                    is Phase.Done -> {
                        Text(
                            when {
                                p.duplicate -> "That order is already in your list."
                                p.lowConfidence > 0 -> "Draft added. ${p.lowConfidence} fields need a look."
                                else -> "Draft added."
                            },
                        )
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            TextButton(onClick = onFinish) { Text("Done") }
                            if (p.orderId != null) Button(onClick = { onOpen(DeliveryShareActivity.orderLink(p.orderId) + "&workspace=" + android.net.Uri.encode(chosen?.id.orEmpty())) }) { Text("Open draft") }
                        }
                    }
                    is Phase.Failed -> {
                        Text(p.message, color = c.textSecondary)
                        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                            TextButton(onClick = onFinish) { Text("Close") }
                            if (chosen != null) Button(onClick = { send() }) { Text("Try again") }
                        }
                    }
                }
            }
        }
    }
}

/** A JPEG at most 2000 px on the long edge (contract 4.5 `dl_photos`), well under the 8 MB limit; null if unreadable. */
private fun resizedJpeg(context: Context, uri: Uri): ByteArray? = runCatching {
    val resolver = context.contentResolver
    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    resolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, bounds) }
    val long = maxOf(bounds.outWidth, bounds.outHeight)
    if (long <= 0) return@runCatching null
    var sample = 1
    while (long / (sample * 2) >= 2000) sample *= 2
    val opts = BitmapFactory.Options().apply { inSampleSize = sample }
    val decoded = resolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, opts) } ?: return@runCatching null
    val scale = 2000f / maxOf(decoded.width, decoded.height)
    val bmp = if (scale < 1f) Bitmap.createScaledBitmap(decoded, (decoded.width * scale).toInt().coerceAtLeast(1), (decoded.height * scale).toInt().coerceAtLeast(1), true) else decoded
    ByteArrayOutputStream().use { out ->
        bmp.compress(Bitmap.CompressFormat.JPEG, 85, out)
        out.toByteArray().takeIf { it.size <= 8 * 1024 * 1024 }
    }
}.getOrNull()
