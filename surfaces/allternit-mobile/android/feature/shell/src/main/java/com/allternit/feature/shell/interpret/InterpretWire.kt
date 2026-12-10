package com.allternit.feature.shell.interpret

import org.json.JSONObject
import java.util.UUID

/** Native mirror of docs/INTERPRET_CONTRACT_V1.ts, including the approved assist amendment.
 * Unknown wire enums fail closed rather than becoming English or a successful terminal turn.
 */
internal object InterpretWire {
    val operations = setOf("assist", "read", "translate", "explain", "follow_up")
    private val statuses = setOf("queued", "running", "completed", "failed", "interrupted", "outcome_unknown")
    private val readiness = setOf("ready", "unconfigured", "unverified", "unsupported", "degraded")
    private val events = setOf("session.updated", "context.updated", "transcript.partial", "transcript.final", "audio.ack", "turn.updated", "speech.chunk", "usage.updated", "error", "pong")
    private fun known(value: String, values: Set<String>) { require(value in values) { "provider-protocol-error: Unknown Interpret value." } }
    fun id(value: String) { UUID.fromString(value) }
    fun response(o: JSONObject): JSONObject {
        if (o.has("languages")) {
            require(o.getInt("version") == 1)
            val languages = o.getJSONObject("languages")
            for (language in interpretLanguages.keys) for (operation in listOf("text", "vision", "stt", "tts", "liveStt")) known(languages.getJSONObject(language).getJSONObject(operation).getString("state"), readiness)
        }
        if (o.has("id") && (o.has("tracks") || o.has("status") || o.has("source"))) id(o.getString("id"))
        if (o.has("tracks")) {
            val tracks = o.getJSONArray("tracks"); require(tracks.length() in 1..2)
            for (i in 0 until tracks.length()) { val t = tracks.getJSONObject(i); known(t.getString("track"), setOf("a", "b")); known(t.getString("sourceLanguage"), interpretLanguages.keys); known(t.getString("targetLanguage"), interpretLanguages.keys); require(t.getInt("epoch") >= 0); if (!t.isNull("participantId")) id(t.getString("participantId")) }
            val contexts = o.getJSONArray("contextIds"); require(contexts.length() <= 20); for (i in 0 until contexts.length()) id(contexts.getString(i))
            known(o.getString("mode"), setOf("single", "two_person")); known(o.getString("state"), setOf("open", "closed")); known(o.getString("preferredLanguage"), interpretLanguages.keys) }
        if (o.has("source")) { known(o.getString("state"), setOf("ready", "processing", "failed")); known(o.getString("coverage"), setOf("image", "pages", "text", "sampled_frames", "frames_and_audio")) }
        if (o.has("status")) {
            known(o.getString("status"), statuses); known(o.getString("track"), setOf("a", "b")); id(o.getString("sessionId"))
            known(o.getString("settlement"), setOf("reserved", "pending", "settled", "released"))
            o.optJSONObject("result")?.let { result ->
                known(result.getString("language"), interpretLanguages.keys)
                if (result.has("resolvedOperation")) known(result.getString("resolvedOperation"), operations - "assist")
                known(result.getString("uncertainty"), setOf("none_reported", "uncertain", "needs_better_source"))
                known(result.getJSONObject("speech").getString("state"), setOf("pending", "ready", "unavailable", "interrupted"))
                for (field in listOf("sourceText", "text")) require(result.getString(field).codePointCount(0, result.getString(field).length) <= 16000)
            }
        }
        o.optJSONArray("items")?.let { array -> for (i in 0 until array.length()) response(array.getJSONObject(i)) }
        return o
    }
    fun event(o: JSONObject) {
        require(o.getInt("version") == 1 && o.getLong("seq") >= 0); id(o.getString("sessionId"))
        val body = o.getJSONObject("body"); known(body.getString("type"), events)
        for (key in listOf("session", "context", "turn")) body.optJSONObject(key)?.let(::response)
        if (body.optString("type") == "transcript.final") known(body.getString("language"), interpretLanguages.keys)
    }
}
