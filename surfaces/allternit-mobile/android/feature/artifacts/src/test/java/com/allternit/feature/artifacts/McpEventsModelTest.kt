package com.allternit.feature.artifacts

import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** MCP Events 4.12: what the phone reads from the overview, the templates and the history (shapes C10, C13, C14; web ai #1643, #1646, #1647). */
class McpEventsModelTest {
    private val overviewJson = """
      {"subscriptions":[{"id":"sub1","connectorId":"linear","name":"issue.assigned","status":"active","botId":"bot1","eventCount":3},
                        {"id":"sub2","connectorId":"github","name":"pull_request.opened","status":"needs_reauth","botId":"bot1","eventCount":0}],
       "watches":[{"watchId":"w1","server":"allternit","event":"approval.requested","sessionId":"s1","eventCount":1,"state":"active"},
                  {"watchId":"w2","server":"stripe","event":"invoice.payment_failed","eventCount":0,"state":"lapsed"}],
       "rules":[{"id":"r1","connectorId":"linear","subscriptionId":"sub1","config":{"botId":"bot1","instructions":"Plan the issue","paused":false}}],
       "recent":[{"at":"2026-12-04T10:00:00Z","text":"Woke Gizzi"}],
       "webhooks":[{"id":"wh1","name":"Deploys","target":"bot1","lastDeliveryAt":null,"status":"active"}]}
    """.trimIndent()

    private fun overview() = parseEventsOverview(Json.parseToJsonElement(overviewJson))

    @Test fun overviewDecodesAllFiveLists() {
        val o = overview()
        assertEquals(listOf("sub1", "sub2"), o.subscriptions.map { it.id })
        assertEquals(listOf("w1", "w2"), o.watches.map { it.watchId })
        assertEquals("bot1", o.rules.single().botId)
        assertEquals("Deploys", o.webhooks.single().name)
        assertEquals(1, o.recent.size)
    }

    @Test fun olderServerWithoutWebhooksReadsAsEmpty() {
        val o = parseEventsOverview(Json.parseToJsonElement("""{"subscriptions":[],"watches":[],"rules":[],"recent":[]}"""))
        assertTrue(o.webhooks.isEmpty())
        assertEquals("Nothing watching yet", o.summary())
    }

    @Test fun eventsRowSummaryCountsWatchingAndNeedsSignIn() {
        // sub1 active + w1 running = 2 watching; sub2 needs sign-in; w2 lapsed is not watching.
        assertEquals("2 watching · 1 needs sign-in", overview().summary())
    }

    @Test fun everyRowKindGetsItsTriggerChip() {
        val rows = eventTasksFromOverview(overview()) { if (it == "bot1") "Gizzi" else null }
        fun chip(titlePart: String) = rows.first { it.title.contains(titlePart) }.trigger.label
        assertEquals("App event", chip("Issue assigned"))
        assertEquals("Allternit event", chip("Approval requested"))
        assertEquals("Webhook", chip("Deploys"))
        assertEquals(listOf(EventTaskKind.Rule, EventTaskKind.Watch, EventTaskKind.Watch, EventTaskKind.Webhook), rows.map { it.kind })
    }

    @Test fun titlesAreReadableNotRawEventNames() {
        val titles = eventTasksFromOverview(overview()) { null }.map { it.title }
        assertTrue(titles.none { it.contains('.') || it.contains('_') })
        assertEquals("Linear · Issue assigned", titles.first())
    }

    @Test fun connectorIdsReadAsBrandNames() {
        assertEquals("GitHub", mcpAppLabel("github"))
        assertEquals("GitLab", mcpAppLabel("gitlab"))
        assertEquals("Google Calendar", mcpAppLabel("google_calendar"))
        assertEquals("Google Calendar", mcpAppLabel("gcal"))
        assertEquals("HubSpot", mcpAppLabel("hubspot"))
        assertEquals("Allternit", mcpAppLabel("allternit-events"))
        assertEquals("Acme", mcpAppLabel("acme"))
        assertEquals("", mcpAppLabel(""))
    }

    @Test fun watchRowTitleUsesTheBrandName() {
        val o = parseEventsOverview(Json.parseToJsonElement("""{"subscriptions":[],"watches":[{"watchId":"w9","server":"github","event":"pull_request.opened","sessionId":"s9","eventCount":0}],"rules":[],"recent":[]}"""))
        val row = eventTasksFromOverview(o) { null }.single()
        assertEquals("GitHub · Pull request opened", row.title)
        assertEquals("s9", row.sessionId)
    }

    @Test fun lapsedWatchAndInactiveWebhookShowAsPaused() {
        val rows = eventTasksFromOverview(overview().copy(webhooks = listOf(EventWebhook("wh2", "Old", "bot1", null, "disabled")))) { null }
        assertTrue(rows.first { it.key == "watch-w2" }.paused)
        assertTrue(rows.first { it.key == "webhook-wh2" }.paused)
        assertFalse(rows.first { it.key == "watch-w1" }.paused)
    }

    @Test fun searchAndBotFilterAreByWords() {
        val rows = eventTasksFromOverview(overview()) { "Gizzi" }
        assertEquals(listOf(EventTaskKind.Webhook), filterEventTasks(rows, "webhook").map { it.kind })
    }

    private val templatesJson = """
      {"templates":[
        {"id":"gh-pr","origin":"allternit","author":"Allternit","title":"GitHub PR opened, review","description":"d","source":{"kind":"connector","connector":"github"},"event":"pull_request.opened","mode":"wake","when":[{"path":"a","op":"eq","value":"b"}],"instruction":"Review it","digestWindowSeconds":60},
        {"id":"appr","origin":"allternit","author":"Allternit","title":"Approval requested","description":"d","source":{"kind":"allternit"},"event":"approval.requested","mode":"watch","when":[],"instruction":""},
        {"id":"c1","origin":"community","author":"sam","title":"Mine","description":"d","source":{"kind":"connector","connector":"linear"},"event":"issue.assigned","mode":"wake","when":[],"instruction":"x"}]}
    """.trimIndent()

    @Test fun templatesSplitOfficialAndCommunity() {
        val t = parseEventTemplates(Json.parseToJsonElement(templatesJson))
        assertEquals(listOf("gh-pr", "appr"), t.filter { it.official }.map { it.id })
        assertEquals(listOf("sam"), t.filter { !it.official }.map { it.author })
    }

    @Test fun useTemplatePrefillsAppEventAndBotChoice() {
        val t = parseEventTemplates(Json.parseToJsonElement(templatesJson))
        assertEquals(WatchPrefill("github", "pull_request.opened", "GitHub PR opened, review", wakeBot = true), prefillFor(t[0]))
        assertFalse(prefillFor(t[1]).wakeBot)
        assertEquals(ALLTERNIT_EVENT_SOURCE, prefillFor(t[1]).connector)
    }

    @Test fun templateForAnAppThatIsNotConnectedSaysConnectFirst() {
        val t = parseEventTemplates(Json.parseToJsonElement(templatesJson))
        assertEquals("Connect GitHub", templateAction(t[0], emptySet()))
        assertEquals("Use template", templateAction(t[0], setOf("github")))
        assertEquals("Use template", templateAction(t[1], emptySet()))
    }

    @Test fun historyShowsTheLastFiveWithWordsForWakes() {
        val lines = (1..7).joinToString(",") { """{"at":"2026-12-04T0$it:00:00Z","kind":"wake","eventCount":$it}""" }
        val words = historyWords(parseWatchHistory(Json.parseToJsonElement("""{"history":[$lines]}""")))
        assertEquals(5, words.size)
        assertEquals("Woke (1 event)", words[0].second)
        assertEquals("Woke (2 events)", words[1].second)
    }

    @Test fun fullHistoryIsNewestFirstWithIosFallbackWords() {
        val j = """{"history":[{"at":"2026-12-04T01:00:00Z","kind":"state","state":"paused"},{"at":"2026-12-04T03:00:00Z","kind":"error"},{"at":"2026-12-04T02:00:00Z","kind":"state"},{"at":"2026-12-04T00:00:00Z","kind":"state","text":"Watch started"}]}"""
        val all = historyAll(parseWatchHistory(Json.parseToJsonElement(j)))
        assertEquals(listOf("Something went wrong", "Changed", "Watch paused", "Watch started"), all.map { it.second })
    }

    @Test fun reauthGivesAnUrlOnlyWhenTheServerSendsOne() {
        assertEquals("https://x/y", reauthUrl(Json.parseToJsonElement("""{"ok":true,"authUrl":"https://x/y"}""")))
        assertEquals(null, reauthUrl(Json.parseToJsonElement("""{"ok":true}""")))
    }
}
