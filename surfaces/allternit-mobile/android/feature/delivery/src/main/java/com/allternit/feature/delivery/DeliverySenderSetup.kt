package com.allternit.feature.delivery

import android.Manifest
import android.content.Intent
import android.net.Uri
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.background
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import com.allternit.core.auth.*
import com.allternit.core.api.ApiResult
import kotlinx.coroutines.launch
import kotlinx.serialization.json.*

/** Explicit owner setup. A registry label never silently guesses that this physical phone is the sender. */
@Composable
fun DeliverySenderSetup(onClose: () -> Unit) {
    BackHandler(onBack = onClose)
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var workspaces by remember { mutableStateOf<List<DeliveryWorkspace>>(emptyList()) }
    var workspace by remember { mutableStateOf<DeliveryWorkspace?>(null) }
    var devices by remember { mutableStateOf<List<Pair<String, String>>>(emptyList()) }
    var device by remember { mutableStateOf<Pair<String, String>?>(null) }
    var inventory by remember { mutableStateOf(DeliverySender.sims(context)) }
    var sim by remember { mutableStateOf<Int?>(null) }
    var notice by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val permissions = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
        inventory = DeliverySender.sims(context)
        notice = if (it.values.all { granted -> granted }) "Permissions granted. Choose your business SIM." else "Sender stays paused without required SMS, phone and notification permissions."
    }
    LaunchedEffect(Unit) {
        when (val r = DeliveryApi.workspaces()) {
            is ApiResult.Ok -> { workspaces = r.value.filter { it.role == "owner" }; workspace = workspaces.singleOrNull() }
            else -> notice = "Couldn't load workspaces. Sign in and try again."
        }
    }
    LaunchedEffect(workspace) {
        device = null; devices = emptyList()
        val ws = workspace ?: return@LaunchedEffect
        val r = DeliverySender.api("GET", "sender-phone/devices", workspace = ws.id)
        if (r is ApiResult.Ok) devices = ((r.value as? JsonObject)?.get("devices") as? JsonArray).orEmpty().mapNotNull {
            val o = it as? JsonObject ?: return@mapNotNull null
            (o.str("id") ?: return@mapNotNull null) to (o.str("label") ?: "Android phone")
        } else notice = "Couldn't load paired phones. Retry after checking sign-in."
    }
    Column(Modifier.fillMaxSize().background(com.allternit.core.design.AllternitTheme.colors.bgPrimary).verticalScroll(rememberScrollState()).padding(20.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text("Delivery business phone", style = MaterialTheme.typography.titleLarge)
        Text(if (DeliveryBusinessSenderService.enabled) "Business sender is enabled" else "Business sender is stopped")
        Text("Select this physical phone from your paired Desktop's Phone Link registry, then its business SIM. After you enable the business sender, approved texts can send while the screen is locked. A persistent notification lets you stop it. It does not start after reboot. Replies are filtered on this phone; only STOP/START/other for delivery contacts is shared.")
        Text("Workspace (owner only)")
        workspaces.forEach { ws -> TextButton(onClick = { workspace = ws }) { Text((if (workspace == ws) "✓ " else "") + ws.name) } }
        if (workspace != null && devices.isEmpty()) {
            Text("Pair this Android phone using Desktop → Phones → Connect Android first. Keep USB debugging on for pairing. Return here after the phone appears. Desktop can be offline after enrollment.")
            TextButton(onClick = { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("https://docs.allternit.com/guides/delivery-business-phone"))) }) { Text("Open Phone Link pairing instructions") }
        }
        devices.forEach { d -> TextButton(onClick = { device = d }) { Text((if (device == d) "✓ " else "") + "This phone: ${d.second} (${d.first.takeLast(8)})") } }
        Button(onClick = { permissions.launch(if (android.os.Build.VERSION.SDK_INT >= 33) arrayOf(Manifest.permission.READ_PHONE_STATE, Manifest.permission.SEND_SMS, Manifest.permission.POST_NOTIFICATIONS) else arrayOf(Manifest.permission.READ_PHONE_STATE, Manifest.permission.SEND_SMS)) }) { Text("Allow approved delivery SMS and select SIM") }
        inventory.forEach { (id, label) -> TextButton(onClick = { sim = id }) { Text((if (sim == id) "✓ " else "") + label) } }
        TextButton(onClick = { permissions.launch(arrayOf(Manifest.permission.RECEIVE_SMS)) }) { Text("Allow business SIM reply classification") }
        notice?.let { Text(it) }
        Button(enabled = !busy && workspace != null && device != null && sim != null && DeliverySender.permitted(context, Manifest.permission.SEND_SMS), onClick = {
            val ws = workspace ?: return@Button
            val d = device ?: return@Button
            val selected = sim ?: return@Button
            val user = (AllternitAuth.state.value as? AuthState.SignedIn)?.account?.userId ?: return@Button
            if (!selectedSimExists(selected, DeliverySender.sims(context).map { it.first })) { notice = "Selected SIM is unavailable."; return@Button }
            busy = true
            scope.launch {
                try {
                    val r = DeliverySender.api("POST", "sender-phone", buildJsonObject { put("device_id", d.first); put("label", d.second); put("sim_subscription_id", selected) }, workspace = ws.id)
                    if (r is ApiResult.Ok) {
                        val token = (r.value as? JsonObject)?.str("sender_token") ?: error("Missing sender credential")
                        DeliveryBusinessSenderService.disable(context)
                        DeliverySender.stop()
                        DeliverySender.save(context, user, ws.id, d.first, selected, token)
                        notice = "Connected. Tap Enable business sender to dispatch already-approved texts while locked."
                    } else notice = "Enrollment refused. Verify owner access and live Phone Link registration."
                } catch (_: Exception) { notice = "Couldn't securely enroll. Nothing will send; retry setup." }
                finally { busy = false }
            }
        }) { Text("Authorize this phone and business SIM") }
        Button(onClick = {
            try { DeliveryBusinessSenderService.enable(context); notice = "Business sender enabled. Stop it using the persistent notification." }
            catch (_: Exception) { notice = "Couldn't enable the service. Enroll this phone, allow phone/SMS/notifications and choose a SIM, then retry while Allternit is open." }
        }) { Text("Enable business sender") }
        TextButton(onClick = { DeliveryBusinessSenderService.disable(context); notice = "Business sender stopped. No boot autostart." }) { Text("Stop business sender") }
        TextButton(onClick = { scope.launch { notice = if (DeliverySender.remove(context)) "Disconnected." else "Stopped locally. Cloud revocation did not complete; retry from workspace settings when online." } }) { Text("Disconnect sender") }
        TextButton(onClick = onClose) { Text("Close") }
    }
}
