package com.allternit.feature.office.company

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.auth.AuthState
import com.allternit.core.design.EmptyArtKind
import com.allternit.core.design.FriendlyState
import com.allternit.core.design.R as DesignR
import com.allternit.feature.office.AutopilotModel
import com.allternit.feature.office.AutopilotSheet
import com.allternit.feature.office.FloorClient
import com.allternit.feature.office.FloorDigest
import com.allternit.feature.office.FloorState
import com.allternit.feature.office.OfficeDigestCard
import com.allternit.feature.office.digestWorthShowing
import com.allternit.feature.office.officeMainBot
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

/** A page with nothing in it yet: moving art, a line, and a way into Set up until there is a company. */
@Composable
internal fun CompanyEmpty(ctx: CompanyContext, title: String, message: String, art: EmptyArtKind) {
    val made = ctx.company.flag("made")
    FriendlyState(
        title = title, message = message, art = art, modifier = Modifier.fillMaxWidth(),
        actionTitle = if (made) null else if (ctx.company.section("setup").isEmpty()) "Set up your company" else "Finish setting up",
        onAction = if (made) null else ({ ctx.go("setup") }),
    )
}

/** What Office tells you before its pages: what happened while you were away, and Autopilot. The same server calls the 3D floor makes. */
internal class HomeTop(val userId: String) {
    val autopilot = AutopilotModel()
    var floor by mutableStateOf<FloorState?>(null)
    var digest by mutableStateOf<FloorDigest?>(null)
    var read by mutableStateOf(false)

    /** Read once per visit, and shown after 30 minutes away. A failed load never marks the visit seen. */
    suspend fun load() {
        FloorClient.state()?.let { floor = it }
        if (read) return
        val d = FloorClient.digest() ?: return
        read = true
        if (digestWorthShowing(d)) digest = d else FloorClient.seen()
    }
}

@Composable
internal fun rememberHomeTop(): HomeTop? {
    val auth by AllternitAuth.state.collectAsState()
    val userId = (auth as? AuthState.SignedIn)?.account?.userId ?: return null
    val top = remember(userId) { HomeTop(userId) }
    LaunchedEffect(top) { top.autopilot.load() }
    LaunchedEffect(top) { top.load() }
    // Leaving counts as seen, so the next card covers only the time away.
    DisposableEffect(top) {
        onDispose { if (top.read) CoroutineScope(SupervisorJob() + Dispatchers.IO).launch { FloorClient.seen() } }
    }
    return top
}

@Composable
internal fun HomeNews(ctx: CompanyContext, top: HomeTop) {
    val scope = rememberCoroutineScope()
    val main = officeMainBot(ctx.bots, top.floor)
    var rules by rememberSaveable { mutableStateOf(false) }
    var pick by rememberSaveable { mutableStateOf(false) }
    var problem by remember { mutableStateOf<String?>(null) }
    val state = top.autopilot.state
    Column(Modifier.fillMaxWidth()) {
        top.digest?.let { away ->
            LaunchedEffect(away) { FloorClient.seen() }
            OfficeDigestCard(
                away, ctx.bots, main?.displayName, onOpenBot = { id -> top.digest = null; ctx.kit.openFullChat(id) },
                onDismiss = { top.digest = null }, modifier = Modifier.padding(vertical = 6.dp),
            )
        }
        // Before there is a company, one that can't be read yet is not worth a warning.
        if (ctx.bots.bots.isNotEmpty() && (ctx.company.flag("made") || state != null)) {
            val icon: @Composable () -> Unit = { CompanyIcon(DesignR.drawable.ph_sparkle) }
            when {
                main == null -> CompanyLine("Pick your main bot", "It runs Autopilot for you", "companyMainBot", onClick = { pick = true }, leading = icon)
                state == null && top.autopilot.loading -> CompanyLine("Autopilot", "Checking", "companyAutopilot", leading = icon)
                state == null -> CompanyLine("Autopilot", "${top.autopilot.problem ?: "It couldn’t load."} Tap to try again.", "companyAutopilot", onClick = { scope.launch { top.autopilot.load() } }, leading = icon)
                else -> {
                    CompanySwitch("Autopilot", problem ?: if (state.enabled) "On, ${many(state.rules.size, "rule")}" else "Off", state.enabled, "companyAutopilotSwitch", leading = icon) { on ->
                        if (!top.autopilot.saving) scope.launch { problem = top.autopilot.setEnabled(on) }
                    }
                    CompanyLine("Autopilot rules", "What it may answer for you", "companyAutopilotRules", onClick = { rules = true }) { CompanyIcon(DesignR.drawable.ph_sliders_horizontal) }
                }
            }
        }
    }
    if (rules) AutopilotSheet(
        model = top.autopilot, mainBot = main, bots = ctx.bots.bots, pods = top.floor?.pods.orEmpty(),
        onOpenBotSettings = { id -> ctx.kit.openBotSettings(id) }, onDismiss = { rules = false },
    )
    if (pick) ctx.kit.MainBotSetup(onDismiss = { pick = false }, onDone = { pick = false; scope.launch { top.load(); top.autopilot.load() } })
}
