package com.allternit.feature.office.company

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.background
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.allternit.core.api.FeatureFlags
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.auth.AuthState
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.EmptyArtKind
import com.allternit.core.design.FriendlyState
import com.allternit.core.design.FriendlyStyle
import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.LibraryHeader
import com.allternit.feature.artifacts.LibrarySpinner
import com.allternit.feature.artifacts.str
import com.allternit.feature.bots.BotModeStore
import com.allternit.feature.bots.BotsOfficeKit
import com.allternit.feature.office.OfficeNeeds
import com.allternit.feature.office.OfficeSignRequestCard
import kotlinx.coroutines.delay

private class PageInfo(val id: String, val label: String, val group: String, val icon: Int)

private val PAGES = listOf(
    PageInfo("today", "Today", "", DesignR.drawable.ph_tray),
    PageInfo("rooms", "Rooms", "", DesignR.drawable.ph_chats_circle),
    PageInfo("computers", "Computers", "", DesignR.drawable.ph_desktop),
    PageInfo("people", "People and teams", "Company", DesignR.drawable.ph_tree_structure),
    PageInfo("renewals", "Renewals", "Company", DesignR.drawable.ph_calendar_blank),
    PageInfo("brain", "Company brain", "What it knows", DesignR.drawable.ph_brain),
    PageInfo("documents", "Documents", "What it knows", DesignR.drawable.ph_file_text),
    PageInfo("business", "Your business", "Setup", DesignR.drawable.ph_buildings),
    PageInfo("setup", "Set up", "Setup", DesignR.drawable.ph_sliders_horizontal),
)

/**
 * Office (web `src/views/office/company`): one list of the company's pages, each a page or two deep.
 * Questions, rooms, chats and computers open on the screens Bots mode already has.
 */
@Composable
internal fun CompanyScreen(bots: BotModeStore, kit: BotsOfficeKit, onBack: () -> Unit) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val auth by AllternitAuth.state.collectAsState()
    val account = (auth as? AuthState.SignedIn)?.account
    if (account == null) {
        Column(Modifier.fillMaxSize().background(c.bgPrimary)) {
            LibraryHeader(title = "Your company", onBack = onBack, backTag = "companyBack")
            FriendlyState(title = "Sign in to open your office", message = "Your company, its bots and what they are working on.", actionTitle = "Sign in", onAction = { kit.openSignIn() }, art = EmptyArtKind.Gizzi)
        }
        return
    }
    val store = remember(account.userId, account.organizationId) { CompanyStore.of(context, account.userId, account.organizationId, account.displayName) }
    val needs = remember(bots, kit) { OfficeNeeds(bots, kit.backend) }
    LaunchedEffect(store) {
        if (bots.bots.isEmpty()) bots.refreshAgents()
        bots.refreshGroups()
        while (true) { bots.refreshThreads(); needs.refresh(); delay(15_000) }
    }
    // On entry and each time the app comes back: what another device saved is picked up.
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    DisposableEffect(store, lifecycle) {
        val seen = LifecycleEventObserver { _, event -> if (event == Lifecycle.Event.ON_RESUME) store.open() }
        lifecycle.addObserver(seen)
        onDispose { lifecycle.removeObserver(seen) }
    }
    // Back online while the page is open: what could not be saved is tried again.
    LaunchedEffect(store, store.trouble) { while (store.trouble == CompanyTrouble.Offline) { delay(20_000); store.retry() } }

    // Signed in again: open what the ended sign-in kept shut.
    LaunchedEffect(store, auth) { if (store.trouble == CompanyTrouble.Account) store.retry() }

    val place = store.path.lastOrNull()
    fun back() { if (!store.back()) onBack() }
    BackHandler(enabled = place != null) { back() }

    val company = store.company
    val catalog = store.catalog
    val ctx = if (company != null && catalog != null) remember(company, catalog, store, bots, kit, needs) { CompanyContext(store, catalog, company, bots, kit, needs) } else null
    val title = when {
        place == null || ctx == null -> company?.str("name")?.takeIf { it.isNotBlank() } ?: "Your company"
        else -> titleOf(ctx, place)
    }
    Column(Modifier.fillMaxSize().background(c.bgPrimary)) {
        LibraryHeader(title = title, onBack = ::back, backTag = "companyBack") {
            if (ctx != null && FeatureFlags.isOn(context, FeatureFlags.OFFICE_FLOOR)) {
                val in3D = place?.page == TOWER_PAGE
                OfficeSwitch(in3D) { if (it) store.showTower(OfficePlace.of(place, ctx.company)) else store.leaveTower() }
            }
        }
        Box(Modifier.weight(1f).fillMaxWidth()) {
            when {
                ctx != null && place == null -> CompanyHome(ctx)
                ctx != null && place != null -> CompanyPageOf(ctx, place)
                store.trouble == CompanyTrouble.Account -> FriendlyState(title = CompanyTrouble.Account.text, message = "Your sign-in ended. Your company is safe in your account.", actionTitle = "Sign in", onAction = { kit.openSignIn() }, art = EmptyArtKind.Gizzi)
                store.trouble == CompanyTrouble.Load -> FriendlyState(
                    FriendlyStyle.Offline, CompanyTrouble.Load.text, "Check your connection and try again.", actionTitle = "Try again", onAction = { store.retry() },
                ) { Icon(painterResource(DesignR.drawable.ph_warning), null, tint = c.textSecondary) }
                else -> LibrarySpinner("Opening your company")
            }
            CompanyNotices(store, Modifier.align(Alignment.BottomCenter).navigationBarsPadding())
        }
    }
}

/** What did not save and what went wrong. */
@Composable
internal fun CompanyNotices(store: CompanyStore, modifier: Modifier = Modifier) {
    Column(modifier) {
        store.problem?.let { CompanyNotice(it, "OK", "companyProblem") { store.problem = null } }
        store.trouble?.takeIf { it != CompanyTrouble.Load && it != CompanyTrouble.Account }?.let { t ->
            if (t == CompanyTrouble.Changed) CompanyNotice(t.text, "OK", "companyTrouble") { store.dismissTrouble() }
            else CompanyNotice(t.text, "Try again", "companyTrouble") { store.retry() }
        }
    }
}

private fun titleOf(ctx: CompanyContext, place: CompanyPlace): String = when (place.page) {
    "team" -> ctx.catalog.team(place.item)?.let { ctx.teamName(it) } ?: "Team"
    "bot" -> ctx.bots.bot(place.item.orEmpty().substringAfter('/'))?.displayName ?: "Bot"
    "seat" -> ctx.seats.firstOrNull { it.id == place.item }?.title ?: "Seat"
    "thing" -> ctx.company.findThing(place.item.orEmpty())?.second?.name ?: "Company brain"
    "ontology" -> "Ontology"
    "document" -> ctx.company.docs().firstOrNull { it.id == place.item }?.name ?: "Document"
    "kind" -> ctx.catalog.business(place.item)?.name ?: "Your business"
    TOWER_PAGE -> "Office"
    else -> PAGES.firstOrNull { it.id == place.page }?.label ?: "Your company"
}

@Composable
private fun CompanyPageOf(ctx: CompanyContext, place: CompanyPlace) {
    // A page of its own per place, so one team's half-typed text never shows on another.
    androidx.compose.runtime.key(place.page, if (place.page == "people" || place.page == "brain") null else place.item) {
        when (place.page) {
            "today" -> TodayPage(ctx)
            "rooms" -> RoomsPage(ctx)
            "computers" -> ComputersPage(ctx)
            "people" -> PeoplePage(ctx, place.item)
            "team" -> TeamPage(ctx, place.item.orEmpty())
            "bot" -> TeamBotPage(ctx, place.item.orEmpty())
            "seat" -> SeatPage(ctx, place.item.orEmpty())
            "renewals" -> RenewalsPage(ctx)
            "brain" -> BrainPage(ctx)
            "ontology" -> OntologyPage(ctx)
            "thing" -> ThingPage(ctx, place.item.orEmpty())
            "documents" -> DocumentsPage(ctx)
            "document" -> DocumentPage(ctx, place.item.orEmpty())
            "business" -> BusinessPage(ctx)
            "kind" -> BusinessKindPage(ctx, place.item.orEmpty())
            TOWER_PAGE -> TowerPage(ctx)
            else -> SetupPage(ctx)
        }
    }
}

@Composable
private fun CompanyHome(ctx: CompanyContext) {
    val company = ctx.company
    val brain = company.brain()
    val waiting = ctx.needs.items.size
    val working = ctx.bots.bots.count { b -> ctx.stateOf(b) == BotState.Working }
    fun line(id: String) = when (id) {
        "today" -> if (waiting > 0) "$waiting waiting for you" else "Nothing needs you"
        "rooms" -> many(ctx.bots.groups.size, "room")
        "computers" -> "$working working"
        "people" -> "${many(ctx.seats.size, "seat")}, ${many(ctx.teams.size, "team")}"
        "renewals" -> many(company.renewals().size, "renewal")
        "brain" -> if (brain == null) "Empty" else "${many(brain.things.size, "thing")}, ${many(brain.types.size, "type")}"
        "documents" -> many(company.docs().size, "document")
        "business" -> company.str("kind")?.takeIf { it.isNotEmpty() } ?: "What kind of business this is"
        else -> "Change how your company is set up"
    }
    val top = rememberHomeTop()
    CompanyList("companyHome") {
        if (top != null) {
            item("sign") { OfficeSignRequestCard(top.userId, Modifier.padding(vertical = 6.dp)) }
            item("news") { HomeNews(ctx, top) }
        }
        if (!company.flag("made")) item("start") {
            CompanyEmpty(ctx, "Your office is empty", "Say what your business does. It builds your teams, their bots and a company brain.", EmptyArtKind.Gizzi)
        }
        PAGES.forEachIndexed { i, p ->
            if (p.group.isNotEmpty() && p.group != PAGES[i - 1].group) item("group-${p.group}") { CompanyTitle(p.group) }
            item(p.id) { CompanyLine(p.label, line(p.id), "companyPage-${p.id}", onClick = { ctx.go(p.id) }) { CompanyIcon(p.icon) } }
        }
    }
}
