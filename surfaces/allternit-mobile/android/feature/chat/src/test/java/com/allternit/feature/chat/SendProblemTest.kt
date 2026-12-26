package com.allternit.feature.chat

import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** What an approve came to (docs/contracts/CONTRACT-need-you.md; iOS NotificationActionsTests). */
class SendProblemTest {
    private fun ok(body: String, approve: Boolean = true) = sendProblem(RuntimeCall.Ok(Json.parseToJsonElement(body)), approve)
    private fun http(status: Int, code: String? = null, message: String? = null, approve: Boolean = true) =
        sendProblem(RuntimeCall.Http(status, code, message), approve)

    @Test
    fun onlyASentOrSilent200IsApproved() {
        assertNull(ok("""{"id":"approval:a","result":{"state":"approved","send":{"state":"sent"}}}"""))
        assertNull(ok("""{"id":"approval:a","result":{"state":"approved"}}"""))
        assertNull(ok("""{"decided":true,"email":{"actioned":true,"status":"sent"}}"""))
        // An older computer says 200 for a send that failed.
        assertEquals(SendProblem.NotSent("Not sent. The channel did not take it."), ok("""{"result":{"send":{"state":"channel_offline"}}}"""))
        assertEquals(SendProblem.Unconfirmed(SendProblem.UNCLEAR), ok("""{"result":{"send":{"state":"unconfirmed"}}}"""))
        assertEquals(SendProblem.NotSent("Not sent. The mail service did not take it."), ok("""{"decided":true,"email":{"actioned":false,"error":"x"}}"""))
    }

    @Test
    fun refusalsKeepTheComputersMessage() {
        assertEquals(SendProblem.NotSent("Not sent. Slack is offline."), http(502, "send_failed", "Not sent. Slack is offline."))
        assertEquals(SendProblem.Unconfirmed("This may have gone out."), http(502, "SEND_UNCONFIRMED", "This may have gone out."))
        assertEquals(SendProblem.Decided("This email was already sent."), http(409, "already_decided", "This email was already sent.", approve = false))
        assertEquals(SendProblem.PersonOnly("Only you can approve this."), http(403, "person_required", "Only you can approve this."))
        // FORBIDDEN_CALLER puts its sentence in `error`, which arrives as the code.
        assertEquals(SendProblem.PersonOnly("An agent can't approve this."), http(403, "An agent can't approve this."))
    }

    @Test
    fun a502WithNoBodyIsUnknownOnlyForAnApprove() {
        assertEquals(SendProblem.Unconfirmed(SendProblem.UNCLEAR), http(502))
        assertNull(http(502, approve = false))
        assertNull(http(503, "runtime_offline"))
        assertNull(http(409, "changed"))
    }

    @Test
    fun aLostConnectionIsUnknownOnlyWhenSomethingMayHaveLeft() {
        val lost = RuntimeCall.Failed("Could not connect.", mayHaveRun = true)
        assertEquals(SendProblem.Unconfirmed(SendProblem.UNCLEAR), sendProblem(lost, approve = true))
        assertNull(sendProblem(lost, approve = false))
        assertNull(sendProblem(RuntimeCall.Failed("Your computer isn't responding."), approve = true))
        assertEquals(true, mayHaveLeft(java.net.SocketTimeoutException()))
        assertEquals(false, mayHaveLeft(java.net.UnknownHostException()))
    }
}
