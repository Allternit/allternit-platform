package com.allternit.feature.automation

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiResult
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.chat.runtimes.RuntimeSessionsClient
import com.allternit.feature.chat.runtimes.TaskBoardActions
import kotlinx.coroutines.launch

/**
 * The Tasks board (iOS TasksBoardScreen, "section: tasks"): the Factory's cards, in three views over the same cards (Board by
 * column, Needs you, By bot; contract 4e), with the Blocked badge, Open live card, and the owner's Pause chain / Resume and
 * Review (Approve, Request changes). A bot's `report_result` never closes a task: only the owner's Approve does.
 */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalLayoutApi::class)
@Composable
internal fun TasksBoardScreen(host: AutomationHost, onScheduled: () -> Unit) {
    val c = AllternitTheme.colors
    val api = remember(host.backend) { AutomationApi(host.backend) }
    val sessions = remember(host.backend) { RuntimeSessionsClient(host.backend) }
    val scope = rememberCoroutineScope()
    var state by remember { mutableStateOf<AResult<BoardData>?>(null) }
    var filter by remember { mutableStateOf<BoardColumn?>(null) }
    var view by remember { mutableStateOf(TasksBoardView.Board) }
    var busyKey by remember { mutableStateOf<String?>(null) }
    var actionError by remember { mutableStateOf<String?>(null) }
    var refreshing by remember { mutableStateOf(false) }
    var tick by remember { mutableIntStateOf(0) }
    LaunchedEffect(tick) { state = api.board() }

    /** One owner action on a card: run it, then reload the board. */
    fun act(card: BoardCard, work: suspend () -> String?) {
        scope.launch {
            busyKey = card.key
            actionError = null
            val failed = work()
            busyKey = null
            if (failed != null) actionError = failed else state = api.board()
        }
    }

    @Composable
    fun ActionButton(title: String, tag: String, enabled: Boolean = true, onClick: () -> Unit) {
        Box(
            Modifier.heightIn(min = 44.dp).clip(RoundedCornerShape(10.dp)).background(c.bgPrimary).testTag(tag)
                .clickable(enabled = enabled, role = Role.Button, onClick = onClick).padding(horizontal = 10.dp),
            contentAlignment = Alignment.Center,
        ) { Text(title, color = if (enabled) c.textPrimary else c.textSecondary, fontSize = 12.sp, fontWeight = FontWeight.Medium, maxLines = 1) }
    }

    @Composable
    fun CardView(card: BoardCard, owner: Boolean) {
        val canReview = owner && card.column == BoardColumn.InReview && card.status != "failed"
        val hasActions = card.runtimeSessionId != null || (owner && card.chainId != null) || canReview
        Column(Modifier.fillMaxWidth().heightIn(min = 44.dp).clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).padding(horizontal = 14.dp, vertical = 12.dp).testTag("tasksBoardCard_${card.nodeId}"), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Text(card.title, color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.Medium)
            Text(card.detailLine, color = c.textSecondary, fontSize = 12.sp)
            if (card.isBlocked) {
                Text(
                    card.blockedLabel, color = c.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.Medium,
                    modifier = Modifier.clip(CircleShape).background(c.bgPrimary).border(1.dp, c.borderSubtle, CircleShape).padding(horizontal = 8.dp, vertical = 3.dp).testTag("tasksBoardBlocked_${card.nodeId}"),
                )
            }
            // Buttons side by side; they wrap to the next line only when one does not fit.
            if (hasActions) FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                card.runtimeSessionId?.let { rs ->
                    ActionButton("Open live card", "tasksBoardLive_${card.nodeId}") {
                        scope.launch {
                            actionError = null
                            val chat = (sessions.get(rs) as? ApiResult.Ok)?.value?.host?.sessionId?.takeIf { it.isNotBlank() }
                            if (chat == null) actionError = "Couldn’t open that card." else host.openSession(chat)
                        }
                    }
                }
                val chain = card.chainId
                if (owner && chain != null) {
                    ActionButton(if (card.chainPaused) "Resume chain" else "Pause chain", "tasksBoardChain_${card.nodeId}", enabled = busyKey != card.key) {
                        act(card) { TaskBoardActions.setChainPaused(host.backend, chain, paused = !card.chainPaused) }
                    }
                }
                if (canReview) {
                    ActionButton("Approve", "tasksBoardApprove_${card.nodeId}", enabled = busyKey != card.key) { act(card) { TaskBoardActions.move(host.backend, card.nodeId, "done") } }
                    ActionButton("Request changes", "tasksBoardChanges_${card.nodeId}", enabled = busyKey != card.key) {
                        act(card) { TaskBoardActions.move(host.backend, card.nodeId, "in-progress", note = "Changes requested") }
                    }
                }
            }
        }
    }

    @Composable
    fun Cards(items: List<BoardCard>, owner: Boolean) {
        Column(verticalArrangement = Arrangement.spacedBy(10.dp)) { items.forEach { CardView(it, owner) } }
    }

    @Composable
    fun Heading(text: String) {
        Text(text.uppercase(), color = c.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, letterSpacing = 0.4.sp)
    }

    PullToRefreshBox(isRefreshing = refreshing, onRefresh = { scope.launch { refreshing = true; state = api.board(); refreshing = false } }, modifier = Modifier.fillMaxSize().testTag("tasksBoard")) {
        when (val s = state) {
            null -> Loading()
            AResult.NoComputer -> NoComputerState { state = null; tick++ }
            is AResult.Failed -> ErrorState("Couldn't load your tasks", s.message, { state = null; tick++ })
            is AResult.Ok -> {
                val cards = s.value.cards
                val owner = s.value.viewerIsOwner
                val needs = BoardCard.needsYou(cards)
                Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 12.dp)) {
                    // Board | Needs you | By bot, with the Needs you count. Each tab is a 44 dp target.
                    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                        TasksBoardView.entries.forEach { tab ->
                            val selected = view == tab
                            Row(
                                Modifier.heightIn(min = 44.dp).clip(RoundedCornerShape(10.dp)).testTag("tasksBoardView_${tab.name}").semantics { this.selected = selected }
                                    .background(if (selected) c.fillNeutral else c.bgPrimary).clickable(role = Role.Tab) { view = tab }.padding(horizontal = 12.dp),
                                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp),
                            ) {
                                Text(tab.label, color = if (selected) c.textPrimary else c.textSecondary, fontSize = 13.sp, fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal)
                                if (tab == TasksBoardView.NeedsYou && needs.isNotEmpty()) {
                                    Text("${needs.size}", color = c.bgPrimary, fontSize = 11.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.clip(CircleShape).background(c.textPrimary).padding(horizontal = 6.dp, vertical = 1.dp))
                                }
                            }
                        }
                    }
                    actionError?.let { Text(it, color = c.textSecondary, fontSize = 13.sp, modifier = Modifier.padding(top = 10.dp)) }
                    when (view) {
                        TasksBoardView.Board -> {
                            Row(Modifier.fillMaxWidth().padding(top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                                Row(Modifier.weight(1f).horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                                    Chip("All", cards.size, filter == null, "tasksBoardAll") { filter = null }
                                    BoardColumn.entries.forEach { col -> Chip(col.label, cards.count { it.column == col }, filter == col, "tasksBoard_${col.name}") { filter = col } }
                                }
                                Text("Scheduled ↗", color = c.textSecondary, fontSize = 12.sp, modifier = Modifier.heightIn(min = 44.dp).testTag("tasksBoardScheduled").clickable(role = Role.Button, onClick = onScheduled).padding(horizontal = 8.dp, vertical = 12.dp))
                            }
                            if (cards.isEmpty()) com.allternit.core.design.InlineEmpty("No tasks yet. Tasks you or your bots add in a chat show up here.", Modifier.padding(top = 14.dp).testTag("tasksBoardEmpty"), art = com.allternit.core.design.EmptyArtKind.Envelope)
                            BoardColumn.entries.forEach { col ->
                                val inCol = cards.filter { it.column == col }
                                if ((filter == null || filter == col) && inCol.isNotEmpty()) {
                                    Column(Modifier.padding(top = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                        Heading("${col.label} · ${inCol.size}")
                                        Cards(inCol, owner)
                                    }
                                }
                            }
                            val f = filter
                            if (f != null && cards.isNotEmpty() && cards.none { it.column == f }) Text("No tasks in this state.", color = c.textSecondary, fontSize = 14.sp, modifier = Modifier.padding(top = 14.dp))
                        }
                        TasksBoardView.NeedsYou ->
                            if (needs.isEmpty()) com.allternit.core.design.InlineEmpty("Nothing needs you right now.", Modifier.padding(top = 14.dp).testTag("tasksBoardNeedsEmpty"), art = com.allternit.core.design.EmptyArtKind.Envelope)
                            else Box(Modifier.padding(top = 16.dp)) { Cards(needs, owner) }
                        TasksBoardView.ByBot -> {
                            val groups = BoardCard.groupByBot(cards)
                            if (groups.isEmpty()) com.allternit.core.design.InlineEmpty("No tasks yet. Tasks you or your bots add in a chat show up here.", Modifier.padding(top = 14.dp), art = com.allternit.core.design.EmptyArtKind.Envelope)
                            groups.forEach { g ->
                                Column(Modifier.padding(top = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                                    Heading("${g.name} · ${g.cards.size}")
                                    Cards(g.cards, owner)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun Chip(title: String, count: Int, selected: Boolean, tag: String, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Row(
        Modifier.heightIn(min = 44.dp).clip(RoundedCornerShape(8.dp)).testTag(tag).semantics { this.selected = selected }
            .background(if (selected) c.fillNeutral else c.bgPrimary).clickable(role = Role.Tab, onClick = onClick).padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Text(title, color = if (selected) c.textPrimary else c.textSecondary, fontSize = 12.sp)
        Text("$count", color = c.textTertiary, fontSize = 12.sp)
    }
}
