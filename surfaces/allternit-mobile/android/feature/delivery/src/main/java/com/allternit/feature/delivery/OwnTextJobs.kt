package com.allternit.feature.delivery

import org.json.JSONArray
import org.json.JSONObject
import java.security.MessageDigest
import java.time.Instant
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/** Nothing was handed to Android. [code] is one of the contract's phone error codes. */
internal class TextRefused(val code: String, message: String) : Exception(message)

/** Where the jobs and replies are kept. */
internal interface TextBook {
    /** Throws when what is kept can't be read: then nothing may be sent. */
    fun read(): JSONObject
    fun write(book: JSONObject)
}

/** Android's end of a send. */
internal interface TextSender {
    /** The switch is on, Android allows texts and the chosen SIM is there. */
    fun ready(): Boolean

    /** The body as Android will send it, in one or more parts. Nothing goes out here. */
    fun split(body: String): List<String>

    /** Hands the parts to Android. What became of each comes back through [OwnTextJobs.part]. */
    fun hand(job: String, to: String, parts: List<String>)
}

/**
 * The texts of a task that go out from this phone (`device.messages.*`, CONTRACT-native-bridge section 4 and
 * CONTRACT-automation-tasks). The person already said yes to the exact number and words on the review screen, and the
 * hash ties this job to that yes. A job is written down before it is sent, so it can never go out twice.
 *
 * Every call names the Allternit account of the computer (`account_id`), and only the account signed in here is served:
 * the helper has a sign-in of its own, so its computer may be someone else's.
 *
 * Only texts to a typed number (`tel:<number>`): this app doesn't ask Android for the texts stored on the phone, so
 * it has no chats to share. For the same reason a read gives only replies that came in after a task's text.
 */
internal class OwnTextJobs(
    private val book: TextBook,
    private val sender: TextSender,
    /** The id of the account signed in to this app, or null when there is none or it can't be told. May block. */
    private val account: () -> String?,
    private val now: () -> Long = System::currentTimeMillis,
    /** How long a call waits for Android's answer. The computer waits 65 seconds and asks again later. */
    private val waitMs: Long = 30_000,
) {
    private val waiting = ConcurrentHashMap<String, CountDownLatch>()

    /** The result of one call. Throws [TextRefused]. */
    fun handle(method: String, p: JSONObject): JSONObject = when (method) {
        "device.messages.send.execute" -> execute(p)
        "device.messages.send.status" -> status(mine(p))
        "device.messages.send.cancel" -> cancel(mine(p))
        "device.messages.read" -> read(mine(p))
        // The helper asks this for itself, without an account: only whether Messages is on.
        "device.messages.describe" -> {
            if (p.has("account_id")) mine(p)
            JSONObject().put("available", sender.ready()).put("minOS", "Android 8")
                .put("executionModes", JSONArray().put("nativeBridge"))
                .put("needsSetup", JSONArray().apply { if (!sender.ready()) put("messages_access") })
        }
        "device.messages.permissions.get" -> {
            mine(p)
            JSONObject().put("platform", "android").put("grants", JSONArray())
        }
        else -> throw TextRefused("unsupported_os", "Allternit on Android can't do this with your messages.")
    }

    /** [p], when the computer that asks has the account signed in here. The ids are never written down or shown. */
    private fun mine(p: JSONObject): JSONObject {
        val theirs = p.text("account_id")
            ?: throw TextRefused("other_account", "The computer didn't say which account it is for. Update Allternit on it.")
        val here = account()?.takeIf { it.isNotBlank() }
            ?: throw TextRefused("device_access_off", "Sign in to Allternit on this phone first.")
        if (theirs != here) throw TextRefused("other_account", "Allternit on this phone is signed in to another account than the computer.")
        return p
    }

    private fun execute(p: JSONObject): JSONObject {
        val job = p.text("job_id")?.takeIf { it.length <= 200 } ?: throw bad("job_id is required.")
        val who = p.text("principal") ?: throw bad("principal is required.")
        val chat = p.text("conversation_id") ?: throw bad("conversation_id is required.")
        val body = p.opt("body") as? String
        if (body.isNullOrBlank() || body.codePointCount(0, body.length) > MAX_BODY) throw bad("body must be 1 to $MAX_BODY characters.")
        val key = p.text("idempotency_key") ?: job
        val hash = textHash(chat, body)

        // The first answer stands, whatever is on or off and whoever is signed in now: a refusal says that nothing went out,
        // and for a job that is written down that may be wrong.
        val open = try { book.read() } catch (_: Exception) { return unknown() }
        earlier(open, who, job, key)?.let { return repeated(it, hash) }

        mine(p)
        if (!who.startsWith(TASK)) throw TextRefused("permission_denied", "Only a task can send a text from this phone.")
        if (!sender.ready()) throw TextRefused("device_access_off", "Messages is off in Allternit on this phone.")
        val to = p.text("to") ?: throw TextRefused("permission_denied", "This phone has no shared chats. Use a phone number.")
        if (!NUMBER.matches(to) || chat != TEL + to) throw bad("The number is not right.")
        if (p.text("payload_hash") != hash) throw TextRefused("changed", "The text is not the one you said yes to. Nothing was sent.")
        val until = p.text("expires_at")?.let { runCatching { Instant.parse(it) }.getOrNull() }
            ?: throw bad("expires_at must be a time.")
        val parts = try { sender.split(body) } catch (_: Exception) { emptyList() }
        if (parts.isEmpty()) throw TextRefused("unsupported_os", "Android can't send this text.")

        val done = CountDownLatch(1)
        synchronized(this) {
            val b = try { book.read() } catch (_: Exception) { return unknown() }
            earlier(b, who, job, key)?.let { return repeated(it, hash) }
            mine(p) // still the same person
            if (now() >= until.toEpochMilli()) throw TextRefused("expired", "The time to send this text ran out. Nothing was sent.")
            prune(b)
            b.part("jobs").put(job, JSONObject().put("who", who).put("key", key).put("hash", hash).put("outcome", "unknown").put("of", parts.size).put("at", now()))
            val number = b.part("numbers").part(to)
            number.put("textedAt", now())
            val tasks = number.list("who")
            if ((0 until tasks.length()).none { tasks.optString(it) == who }) tasks.put(who)
            // Not kept means not sent: without the note a repeat could go out twice.
            try { book.write(b) } catch (_: Exception) { throw TextRefused("confirmation_required", "This phone couldn't save the job. Nothing was sent.") }
            waiting[job] = done
        }
        return try {
            sender.hand(job, to, parts)
            done.await(waitMs, TimeUnit.MILLISECONDS)
            answer(kept(job))
        } catch (_: Exception) {
            unknown() // it may have gone
        } finally {
            waiting.remove(job)
        }
    }

    /** Android's answer for one part of a text. It may come after the wait, or after the app was closed and started again. */
    @Synchronized
    fun part(job: String, index: Int, sent: Boolean) {
        runCatching {
            val b = book.read()
            val j = b.part("jobs").optJSONObject(job) ?: return@runCatching
            val seen = j.part("parts")
            if (!seen.has("$index")) seen.put("$index", sent)
            val went = seen.keys().asSequence().count { seen.optBoolean(it) }
            j.put("outcome", outcome(j.optInt("of"), went, seen.length() - went))
            book.write(b)
            if (seen.length() >= j.optInt("of")) waiting[job]?.countDown()
        }
    }

    @Synchronized
    private fun kept(job: String): String = book.read().part("jobs").optJSONObject(job)?.optString("outcome", "unknown") ?: "unknown"

    private fun earlier(b: JSONObject, who: String, job: String, key: String): JSONObject? {
        val jobs = b.part("jobs")
        jobs.optJSONObject(job)?.let { return it }
        return jobs.keys().asSequence().mapNotNull { jobs.optJSONObject(it) }.firstOrNull { it.optString("who") == who && it.optString("key") == key }
    }

    private fun repeated(first: JSONObject, hash: String): JSONObject {
        // A job called off before it came has no text to compare.
        if (first.has("hash") && first.optString("hash") != hash) throw TextRefused("changed", "That job was already used for a different text.")
        return answer(first.optString("outcome", "unknown"))
    }

    private fun status(p: JSONObject): JSONObject {
        val id = p.text("job_id") ?: throw bad("job_id is required.")
        val j = runCatching { book.read().part("jobs").optJSONObject(id) }.getOrNull()
        if (j == null || j.optString("who") != p.text("principal")) return unknown(known = false)
        return answer(j.optString("outcome", "unknown"))
    }

    /** Android can't take back a text, so only a job that hasn't come yet can be called off. */
    @Synchronized
    private fun cancel(p: JSONObject): JSONObject {
        val id = p.text("job_id") ?: throw bad("job_id is required.")
        val b = try { book.read() } catch (_: Exception) { return JSONObject().put("cancelled", false) }
        val jobs = b.part("jobs")
        jobs.optJSONObject(id)?.let { return JSONObject().put("cancelled", it.optString("outcome") == "cancelled") }
        jobs.put(id, JSONObject().put("who", p.text("principal").orEmpty()).put("key", id).put("outcome", "cancelled").put("at", now()))
        return JSONObject().put("cancelled", runCatching { book.write(b) }.isSuccess)
    }

    private fun read(p: JSONObject): JSONObject {
        if (!sender.ready()) throw TextRefused("device_access_off", "Messages is off in Allternit on this phone.")
        val chat = p.text("conversation_id") ?: throw bad("conversation_id is required.")
        val b = try { book.read() } catch (_: Exception) { throw TextRefused("stale_data", "This phone can't read its replies right now.") }
        val number = b.part("numbers").optJSONObject(chat.removePrefix(TEL)).takeIf { chat.startsWith(TEL) }
        val tasks = number?.list("who")
        // A task sees replies only from someone it texted itself.
        if (number == null || tasks == null || (0 until tasks.length()).none { tasks.optString(it) == p.text("principal") }) {
            throw TextRefused("permission_denied", "This task has not texted this number.")
        }
        val kept = number.list("in")
        val limit = p.optInt("limit", 50).coerceIn(1, MAX_REPLIES)
        val out = JSONArray()
        for (i in maxOf(0, kept.length() - limit) until kept.length()) {
            val m = kept.getJSONObject(i)
            out.put(JSONObject().put("id", m.getString("id")).put("date", Instant.ofEpochMilli(m.getLong("at")).toString())
                .put("from_me", false).put("sender", chat.removePrefix(TEL)).put("body", m.getString("body")).put("attachments", JSONArray()))
        }
        return JSONObject()
            .put("conversation", JSONObject().put("id", chat).put("title", chat.removePrefix(TEL)).put("is_group", false).put("service", "sms").put("message_count", kept.length()))
            .put("messages", out)
            .put("cursor", JSONObject.NULL)
    }

    /**
     * A text came in. Kept only when it is from a number a task texted in the last days. True when it was kept.
     * Its time is when it got here: the network's own clock ([sentAt]) can be behind the text it answers.
     */
    @Synchronized
    fun received(from: String, body: String, sentAt: Long): Boolean {
        val b = try { book.read() } catch (_: Exception) { return false }
        prune(b)
        val number = b.part("numbers").optJSONObject(from) ?: return false
        val kept = number.list("in")
        val id = "in_" + sha("$from\u0000$sentAt\u0000$body").take(24)
        if ((0 until kept.length()).any { kept.getJSONObject(it).optString("id") == id }) return true
        kept.put(JSONObject().put("id", id).put("at", now()).put("body", body))
        while (kept.length() > MAX_REPLIES) kept.remove(0)
        return runCatching { book.write(b) }.isSuccess
    }

    /** Forget the numbers and replies. What was sent stays written down (no words, no number), so nothing goes out twice. */
    @Synchronized
    fun forgetPeople() {
        val b = book.read()
        b.put("numbers", JSONObject())
        prune(b)
        book.write(b)
    }

    private fun prune(b: JSONObject) {
        val jobs = b.part("jobs")
        jobs.keys().asSequence().toList().forEach { if (now() - (jobs.optJSONObject(it)?.optLong("at") ?: 0L) > KEEP_MS) jobs.remove(it) }
        val numbers = b.part("numbers")
        numbers.keys().asSequence().toList().forEach { if (now() - (numbers.optJSONObject(it)?.optLong("textedAt") ?: 0L) > KEEP_MS) numbers.remove(it) }
    }

    private fun bad(message: String) = TextRefused("bad_request", message)

    private fun unknown(known: Boolean = true) = JSONObject().put("outcome", "unknown")
        .put("evidence", JSONObject().put("found_outgoing", false).put("job_known", known))

    private fun answer(outcome: String) = if (outcome == "unknown") unknown() else JSONObject().put("outcome", outcome)
        .put("evidence", JSONObject().put("found_outgoing", false).put("job_known", true).put("route", "sms_manager"))

    companion object {
        const val TEL = "tel:"
        const val TASK = "workflow:"
        const val MAX_BODY = 4000
        const val MAX_REPLIES = 100
        /** A step waits up to 7 days for a reply; a day more for a late one. */
        const val KEEP_MS = 8L * 24 * 3600 * 1000
        val NUMBER = Regex("\\+[1-9][0-9]{6,14}")

        /** `payload_hash`, the same bytes as the computer and the iPhone. */
        fun textHash(chat: String, body: String): String = sha("phone.messages.send/v1\u0000$chat\u0000$body")

        private fun sha(s: String) = MessageDigest.getInstance("SHA-256").digest(s.toByteArray(Charsets.UTF_8)).joinToString("") { "%02x".format(it) }

        /** What [parts] results from Android mean: all went out, none did, or it can't be told. */
        fun outcome(parts: Int, sent: Int, failed: Int): String = when {
            parts < 1 -> "unknown"
            sent == parts -> "submitted_to_os"
            failed == parts -> "failed"
            else -> "unknown"
        }

        private fun JSONObject.text(name: String): String? = (opt(name) as? String)?.takeIf { it.isNotBlank() }
        private fun JSONObject.part(name: String): JSONObject = optJSONObject(name) ?: JSONObject().also { put(name, it) }
        private fun JSONObject.list(name: String): JSONArray = optJSONArray(name) ?: JSONArray().also { put(name, it) }
    }
}
