package com.allternit.feature.chat

import androidx.compose.runtime.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.background
import androidx.activity.compose.BackHandler
import androidx.compose.material3.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import com.allternit.core.api.*
import com.allternit.core.api.gen.AllternitApi
import com.allternit.core.auth.AllternitAuth
import com.allternit.feature.delivery.*
import kotlinx.serialization.json.*

/** Delivery deep links open the real MCP resource in the existing native app host. No new rail. */
@Composable
fun DeliveryAppScreen(intake: String?, requestedWorkspace: String?, onClose: () -> Unit) {
    BackHandler(onBack = onClose)
    val context = LocalContext.current
    val backend = remember { val http = ApiClients.okHttp(AllternitAuth.tokenProvider); ChatBackend(http, AllternitApi(http, ApiConfig()), context = context) }
    var all by remember { mutableStateOf<List<Pair<String,String>>?>(null) }
    var selected by remember { mutableStateOf<String?>(null) }
    var error by remember { mutableStateOf<String?>(null) }
    var setup by remember { mutableStateOf(false) }
    LaunchedEffect(requestedWorkspace) {
        try {
            all = DeliverySession.workspaces()
            selected = requestedWorkspace?.takeIf { id -> all!!.any { it.first == id } } ?: all!!.singleOrNull()?.first
            DeliverySession.workspace = selected
        } catch (_: Exception) { error = "Couldn't load Delivery. Reopen after checking sign-in and connection." }
    }
    DisposableEffect(Unit) { onDispose { DeliverySession.workspace = null } }
    if (setup) { DeliverySenderSetup { setup = false }; return }
    Column(Modifier.fillMaxSize().background(com.allternit.core.design.AllternitTheme.colors.bgPrimary).padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Row { TextButton(onClick = onClose) { Text("Close") }; TextButton(onClick = { setup = true }) { Text("Business phone setup") } }
        error?.let { Text(it) }
        if (all == null && error == null) CircularProgressIndicator()
        if (all != null && all!!.size > 1) {
            Text("Delivery workspace")
            all!!.forEach { (id, name) -> TextButton(onClick = { selected = id; DeliverySession.workspace = id }) { Text((if (selected == id) "✓ " else "") + name) } }
        }
        if (all != null && (selected != null || all!!.isEmpty())) key(selected, intake) {
            McpAppHostLayer(backend, resetKey = selected) {
                AnswerCardTail(AnswerExtras(app = AnswerAppRegion(
                    serverId = DELIVERY_CONNECTOR, resourceUri = DeliveryTracking.APP_RESOURCE_URI, title = "Delivery",
                    toolInput = buildJsonObject { intake?.let { put("intake", it) }; selected?.let { put("workspace_id", it) } }, height = 480.0,
                )), "delivery-deep-link-${selected.orEmpty()}", backend)
            }
        }
    }
}
