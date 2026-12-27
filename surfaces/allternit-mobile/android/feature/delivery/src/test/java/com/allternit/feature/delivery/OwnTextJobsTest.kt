package com.allternit.feature.delivery

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import java.time.Instant

class OwnTextJobsTest {
    private val to = "+16125550123"
    private val task = "workflow:atm_12345678"
    private var time = Instant.parse("2027-01-05T15:00:00Z").toEpochMilli()

    /** Keeps the words of the file, so every read is a fresh copy as on the phone. */
    private class Book : TextBook {
        var kept = "{}"
        var readable = true
        var writable = true
        override fun read(): JSONObject { check(readable); return JSONObject(kept) }
        override fun write(book: JSONObject) { check(writable); kept = book.toString() }
    }

    private class Sender : TextSender {
        var on = true
        var parts = 1
        val went = ArrayList<String>()
        var answer: (String) -> Unit = {}
        override fun ready() = on
        override fun split(body: String) = List(parts) { body }
        override fun hand(job: String, to: String, parts: List<String>) { went.add("$job $to ${parts[0]}"); answer(job) }
    }

    private val book = Book()
    private val sender = Sender()
    private var signedIn: String? = "user_mia"
    private fun jobs() = OwnTextJobs(book, sender, { signedIn }, { time }, waitMs = 20)

    private fun send(job: String = "pmj1", body: String = "Running late, see you at 3", who: String = task) = JSONObject()
        .put("account_id", "user_mia").put("principal", who).put("job_id", job).put("idempotency_key", "key-$job").put("conversation_id", "tel:$to").put("to", to)
        .put("body", body).put("payload_hash", OwnTextJobs.textHash("tel:$to", body)).put("expires_at", "2027-01-05T15:30:00Z").put("timeout_s", 60)

    private fun OwnTextJobs.run(p: JSONObject) = handle("device.messages.send.execute", p).getString("outcome")
    private fun OwnTextJobs.status(job: String = "pmj1") =
        handle("device.messages.send.status", JSONObject().put("account_id", "user_mia").put("principal", task).put("job_id", job)).getString("outcome")

    private fun refused(code: String, call: () -> Unit) {
        try { call() } catch (e: TextRefused) { assertEquals(code, e.code); return }
        fail("not refused")
    }

    @Test fun theHashIsTheOneTheComputerMakes() {
        assertEquals("f16d277950477b6d094d8d1c99fc6f570706a376b87128af04f66848d5e9d53a", OwnTextJobs.textHash("tel:+16125550123", "Running late, see you at 3"))
    }

    @Test fun aRepeatGetsTheFirstAnswerAndNothingGoesOutAgain() {
        val j = jobs()
        sender.answer = { j.part(it, 0, true) }
        assertEquals("submitted_to_os", j.run(send()))
        assertEquals("submitted_to_os", j.run(send()))
        // Also after the app was started again, with the switch off and the time over.
        sender.on = false
        time += 3_600_000
        assertEquals("submitted_to_os", jobs().run(send()))
        assertEquals(1, sender.went.size)
        refused("changed") { j.run(send(body = "Something else")) }
        assertEquals(1, sender.went.size)
    }

    @Test fun aLostAnswerIsUnknownUntilAndroidSaysMore() {
        val j = jobs()
        assertEquals("unknown", j.run(send()))
        assertEquals("unknown", j.run(send()))
        assertEquals(1, sender.went.size)
        val again = jobs() // the app was closed in between
        again.part("pmj1", 0, true)
        assertEquals("submitted_to_os", again.status())
        assertEquals("unknown", again.status("pmj_other"))
    }

    @Test fun oneOfTwoPartsIsNeitherSentNorFailed() {
        sender.parts = 2
        val j = jobs()
        sender.answer = { j.part(it, 0, true); j.part(it, 1, false) }
        assertEquals("unknown", j.run(send("pmj1")))
        sender.answer = { j.part(it, 0, false); j.part(it, 1, false) }
        assertEquals("failed", j.run(send("pmj2")))
        sender.answer = { j.part(it, 1, true); j.part(it, 1, true) }
        assertEquals("unknown", j.run(send("pmj3")))
    }

    @Test fun nothingGoesOutWithoutTheSwitchTheRightWordsAndTime() {
        val j = jobs()
        refused("changed") { j.run(send().put("body", "Changed on the way")) }
        refused("changed") { j.run(send().put("payload_hash", "0".repeat(64))) }
        refused("bad_request") { j.run(send().put("to", "+16125550199")) }
        refused("permission_denied") { j.run(send().apply { remove("to") }) }
        refused("permission_denied") { j.run(send(who = "bot:b1")) }
        sender.on = false
        refused("device_access_off") { j.run(send()) }
        sender.on = true
        time = Instant.parse("2027-01-05T15:30:00Z").toEpochMilli()
        refused("expired") { j.run(send()) }
        assertTrue(sender.went.isEmpty())
    }

    @Test fun onlyTheAccountSignedInHereIsServed() {
        val j = jobs()
        fun all(account: String?, code: String) {
            refused(code) { j.run(send().put("account_id", account)) }
            for (method in listOf("send.status", "send.cancel", "read", "permissions.get")) refused(code) {
                j.handle("device.messages.$method", JSONObject().put("account_id", account).put("principal", task).put("job_id", "pmj1").put("conversation_id", "tel:$to"))
            }
        }
        all("user_someone_else", "other_account")
        all("", "other_account")
        all(null, "other_account") // put(name, null) leaves the name out
        signedIn = null
        all("user_mia", "device_access_off")
        assertTrue(sender.went.isEmpty())
        // Nothing was written down either, so the right account can still send it.
        signedIn = "user_mia"
        j.run(send())
        assertEquals(1, sender.went.size)
        assertFalse(book.kept.contains("user_mia"))
    }

    @Test fun whoSwitchesAccountsWhileATextIsOnItsWaySendsNothing() {
        val seen = ArrayDeque(listOf("user_mia", "user_someone_else"))
        val j = OwnTextJobs(book, sender, { seen.removeFirst() }, { time }, waitMs = 20)
        refused("other_account") { j.run(send()) }
        assertTrue(sender.went.isEmpty())
    }

    @Test fun aRepeatIsAnsweredWhoeverIsSignedInAndNeverSentAgain() {
        val j = jobs()
        sender.answer = { j.part(it, 0, true) }
        j.run(send())
        signedIn = "user_someone_else"
        assertEquals("submitted_to_os", j.run(send()))
        assertEquals(1, sender.went.size)
    }

    @Test fun theHelperMayAskWhetherMessagesIsOn() {
        val j = jobs()
        assertTrue(j.handle("device.messages.describe", JSONObject()).getBoolean("available"))
        refused("other_account") { j.handle("device.messages.describe", JSONObject().put("account_id", "user_someone_else")) }
    }

    @Test fun aJobThatCannotBeWrittenDownIsNotSent() {
        book.writable = false
        refused("confirmation_required") { jobs().run(send()) }
        book.readable = false
        assertEquals("unknown", jobs().run(send()))
        assertTrue(sender.went.isEmpty())
    }

    @Test fun aJobCalledOffBeforeItCameIsNotSent() {
        val j = jobs()
        assertTrue(j.handle("device.messages.send.cancel", JSONObject().put("account_id", "user_mia").put("principal", task).put("job_id", "pmj1")).getBoolean("cancelled"))
        assertEquals("cancelled", j.run(send()))
        assertTrue(sender.went.isEmpty())
    }

    @Test fun onlyRepliesFromPeopleTheTaskTextedAreKeptAndRead() {
        val j = jobs()
        fun read(who: String = task) = j.handle("device.messages.read", JSONObject().put("account_id", "user_mia").put("principal", who).put("conversation_id", "tel:$to").put("limit", 50))
        assertFalse(j.received(to, "Before any text", time))
        j.run(send())
        time += 60_000
        assertTrue(j.received(to, "Ok, thanks", time - 5_000))
        assertTrue(j.received(to, "Ok, thanks", time - 5_000)) // the same one again
        assertFalse(j.received("+16125550199", "Someone else", time))
        val m = read().getJSONArray("messages")
        assertEquals(1, m.length())
        assertEquals("Ok, thanks", m.getJSONObject(0).getString("body"))
        assertFalse(m.getJSONObject(0).getBoolean("from_me"))
        assertEquals("2027-01-05T15:01:00Z", m.getJSONObject(0).getString("date"))
        refused("permission_denied") { read("workflow:atm_other000") }
        // Turning Messages off forgets the people, never that the text went out.
        j.forgetPeople()
        refused("permission_denied") { read() }
        assertFalse(book.kept.contains(to))
        j.run(send())
        assertEquals(1, sender.went.size)
    }

    @Test fun noCallCanTurnMessagesOn() {
        refused("unsupported_os") { jobs().handle("device.messages.access.request", JSONObject()) }
    }
}
