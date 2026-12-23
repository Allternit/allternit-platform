package com.allternit.feature.chat

import androidx.compose.runtime.*
import androidx.browser.customtabs.CustomTabsClient
import androidx.browser.customtabs.CustomTabsIntent
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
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
    key(requestedWorkspace, intake) {
        DeliveryScreenContent(intake, requestedWorkspace, onClose)
    }
}

@Composable
private fun DeliveryScreenContent(intake: String?, requestedWorkspace: String?, onClose: () -> Unit) {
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
            if (requestedWorkspace != null && all!!.none { it.first == requestedWorkspace }) {
                all = null
                error = "This Delivery workspace is unavailable for your account."
                return@LaunchedEffect
            }
            selected = requestedWorkspace ?: all!!.singleOrNull()?.first
            DeliverySession.workspace = selected
        } catch (_: Exception) { error = "Couldn't load Delivery. Reopen after checking sign-in and connection." }
    }
    DisposableEffect(Unit) { onDispose { DeliverySession.workspace = null } }
    val senderAvailable = DeliveryBusinessSenderService.available(LocalContext.current)
    if (senderAvailable && setup) { DeliverySenderSetup { setup = false }; return }
    Column(Modifier.fillMaxSize().background(com.allternit.core.design.AllternitTheme.colors.bgPrimary).padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Row { TextButton(onClick = onClose) { Text("Close") }; if (senderAvailable) TextButton(onClick = { setup = true }) { Text("Business phone setup") } }
        error?.let { Text(it) }
        if (all == null && error == null) CircularProgressIndicator()
        if (all != null && all!!.size > 1) {
            Text("Delivery workspace")
            all!!.forEach { (id, name) -> TextButton(onClick = { selected = id; DeliverySession.workspace = id }) { Text((if (selected == id) "✓ " else "") + name) } }
        }
        if (all != null && (selected != null || all!!.isEmpty())) key(selected, intake) {
            val scopedOrder = intake.takeIf { requestedWorkspace == null || requestedWorkspace == selected }
            selected?.let { DeliveryServicePanel(it, scopedOrder) }
            McpAppHostLayer(backend, resetKey = selected) {
                AnswerCardTail(AnswerExtras(app = AnswerAppRegion(
                    serverId = DELIVERY_CONNECTOR, resourceUri = DeliveryTracking.APP_RESOURCE_URI, title = "Delivery",
                    toolInput = buildJsonObject { scopedOrder?.let { put("intake", it) }; selected?.let { put("workspace_id", it) } }, height = 480.0,
                )), "delivery-deep-link-${selected.orEmpty()}", backend)
            }
        }
    }
}

@Composable
private fun DeliveryServicePanel(workspace: String, initialOrder: String?) {
    var show by remember { mutableStateOf(false) }
    TextButton(onClick = { show = true }) { Text("Service summary and links") }
    if (!show) return
    val context = LocalContext.current
    var order by remember { mutableStateOf(initialOrder.orEmpty()) }
    var loading by remember { mutableStateOf(false) }
    var result by remember { mutableStateOf<String?>(null) }
    val url = DeliveryLinks.appUrl(workspace, order.takeIf { it.isNotEmpty() })
    if (loading) LaunchedEffect(workspace, order) {
        result = null
        try {
            result = DeliverySession.serviceSummary(workspace, order)
        } catch (e: kotlinx.coroutines.CancellationException) {
            throw e
        } catch (_: Exception) {
            result = "Summary unavailable. Check service setup, order ID and workspace access."
        } finally {
            loading = false
        }
    }
    AlertDialog(
        onDismissRequest = { show = false },
        title = { Text("Service summary and links") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(value = order, onValueChange = { order = it; result = null },
                    singleLine = true, enabled = !loading, isError = url == null, label = { Text("Order ID (dlo_…)") })
                if (url == null) Text("Enter a valid Delivery order ID.")
                Button(enabled = !loading && url != null && order.isNotEmpty(), onClick = { loading = true }) { Text("Load summary") }
                if (loading) CircularProgressIndicator()
                result?.let { Text(it) }
                TextButton(enabled = url != null, onClick = {
                    try {
                        // Pin a browser so the verified Delivery app link cannot reopen this sheet.
                        val browser = requireNotNull(CustomTabsClient.getPackageName(context, emptyList<String>()))
                        val tab = CustomTabsIntent.Builder().build()
                        tab.intent.setPackage(browser)
                        tab.launchUrl(context, android.net.Uri.parse(requireNotNull(url)))
                    } catch (_: Exception) {
                        result = "Couldn't open a browser. Manage links in the Delivery screen."
                    }
                }) { Text(if (order.isEmpty()) "Open signed-in Delivery" else "Open order and links") }
                Text("Sign in as owner or dispatcher to manage customer and rep links.")
            }
        },
        confirmButton = { TextButton(onClick = { show = false }) { Text("Done") } },
    )
}
