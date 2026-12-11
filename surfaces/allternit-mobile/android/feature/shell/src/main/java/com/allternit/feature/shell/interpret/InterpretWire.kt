package com.allternit.feature.shell.interpret

import org.json.JSONArray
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
    /** Capability entry. Speech fields are optional so older servers still decode; present values must be known. */
    fun capability(c: JSONObject) {
        known(c.getString("state"), readiness)
        if (c.has("provider") && !c.isNull("provider")) known(c.getString("provider"), setOf("openrouter", "azure", "addis", "openai_compat"))
        if (c.has("sttMode") && !c.isNull("sttMode")) known(c.getString("sttMode"), setOf("live", "segmented"))
        if (c.has("tts") && !c.isNull("tts")) known(c.getString("tts"), setOf("ready", "unsupported"))
        if (c.has("evidence") && !c.isNull("evidence")) known(c.getString("evidence"), setOf("validated", "demo-unreviewed"))
    }
    /** True when the capability rests on the account-scoped demo grant; the UI must show an "Unreviewed demo" badge. */
    fun isDemoUnreviewed(capability: JSONObject?): Boolean = capability?.optString("evidence") == "demo-unreviewed"
    const val DEMO_GRANT_LABEL = "internal-demo-unreviewed-2026-12"
    val guestErrors = setOf("invite-expired", "invite-used", "guests-disabled", "budget-exhausted", "rate-limited")
    private fun <T> enumOf(values: Iterable<T>, wire: (T) -> String, value: String): T = values.firstOrNull { wire(it) == value } ?: throw IllegalArgumentException("provider-protocol-error: Unknown Interpret value.")
    fun deviceClass(value: String) = enumOf(InterpretDeviceClass.entries, { it.wire }, value)
    fun audioRoute(value: String) = enumOf(InterpretAudioRoute.entries, { it.wire }, value)
    fun conversationMode(value: String) = enumOf(InterpretConversationMode.entries, { it.wire }, value)
    fun language(value: String): String { known(value, interpretLanguages.keys); return value }
    fun response(o: JSONObject): JSONObject {
        if (o.optJSONObject("languages") != null) { // InterpretProfile.languages is an array and never reaches here
            require(o.getInt("version") == 1)
            val languages = o.getJSONObject("languages")
            for (language in interpretLanguages.keys) for (operation in listOf("text", "vision", "stt", "tts", "liveStt")) capability(languages.getJSONObject(language).getJSONObject(operation))
        }
        if (o.has("id") && (o.has("tracks") || o.has("status") || o.has("source"))) id(o.getString("id"))
        if (o.has("tracks")) {
            val tracks = o.getJSONArray("tracks"); require(tracks.length() in 1..2)
            for (i in 0 until tracks.length()) { val t = tracks.getJSONObject(i); known(t.getString("track"), setOf("a", "b")); known(t.getString("sourceLanguage"), interpretLanguages.keys); known(t.getString("targetLanguage"), interpretLanguages.keys); require(t.getInt("epoch") >= 0); if (!t.isNull("participantId")) id(t.getString("participantId")) }
            val contexts = o.getJSONArray("contextIds"); require(contexts.length() <= 20); for (i in 0 until contexts.length()) id(contexts.getString(i))
            known(o.getString("mode"), setOf("single", "two_person")); if (!o.isNull("conversationMode") && o.has("conversationMode")) known(o.getString("conversationMode"), InterpretConversationMode.entries.map { it.wire }.toSet()); known(o.getString("state"), setOf("open", "closed")); known(o.getString("preferredLanguage"), interpretLanguages.keys) }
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

/** Wire values match INTERPRET_CONTRACT_V1.ts exactly (lowercase / snake_case strings). */
internal enum class InterpretDeviceClass(val wire: String) { Phone("phone"), Tablet("tablet"), Desktop("desktop"), Kiosk("kiosk"), Web("web"), Link("link"), Pack("pack") }
internal enum class InterpretAudioRoute(val wire: String) { Builtin("builtin"), Bluetooth("bluetooth"), Wired("wired"), Usb("usb"), Speakerphone("speakerphone"), SystemAudio("system_audio") }
internal enum class InterpretConversationMode(val wire: String) { Personal("personal"), FaceToFace("face_to_face"), TwoHeadset("two_headset"), Kiosk("kiosk"), Call("call") }
internal enum class InterpretStaffInviteRole(val wire: String) { Staff("staff"), Admin("admin") }
internal enum class InterpretSetupItem(val wire: String) { Org("org"), Staff("staff"), Languages("languages"), Vocabulary("vocabulary"), Budget("budget"), Desk("desk"), Guests("guests") }

/** Speech capability extras on a Capability entry; every field nullable so older servers decode. */
internal data class InterpretSpeechCapability(val provider: String?, val sttMode: String?, val tts: String?, val evidence: String?, val evidenceId: String?) {
    val isDemoUnreviewed: Boolean get() = evidence == "demo-unreviewed"
    companion object {
        fun from(c: JSONObject): InterpretSpeechCapability {
            InterpretWire.capability(c)
            fun s(k: String) = if (c.has(k) && !c.isNull(k)) c.getString(k) else null
            return InterpretSpeechCapability(s("provider"), s("sttMode"), s("tts"), s("evidence"), s("evidenceId"))
        }
    }
}

internal data class InterpretDeviceProfile(val deviceClass: InterpretDeviceClass, val input: InterpretAudioRoute, val output: InterpretAudioRoute) {
    fun toJson(): JSONObject = JSONObject().put("deviceClass", deviceClass.wire).put("input", input.wire).put("output", output.wire)
    companion object {
        fun from(o: JSONObject) = InterpretDeviceProfile(InterpretWire.deviceClass(o.getString("deviceClass")), InterpretWire.audioRoute(o.getString("input")), InterpretWire.audioRoute(o.getString("output")))
    }
}

internal data class InterpretProfile(val languages: List<String>, val consentVersion: String?, val consentAt: String?, val onboardedAt: String?, val deviceProfile: InterpretDeviceProfile?) {
    fun toJson(): JSONObject = JSONObject()
        .put("languages", JSONArray(languages))
        .put("consentVersion", consentVersion ?: JSONObject.NULL).put("consentAt", consentAt ?: JSONObject.NULL)
        .put("onboardedAt", onboardedAt ?: JSONObject.NULL).put("deviceProfile", deviceProfile?.toJson() ?: JSONObject.NULL)
    companion object {
        fun from(o: JSONObject): InterpretProfile {
            val array = o.getJSONArray("languages"); require(array.length() <= interpretLanguages.size)
            fun s(k: String) = if (o.has(k) && !o.isNull(k)) o.getString(k) else null
            return InterpretProfile(List(array.length()) { InterpretWire.language(array.getString(it)) }, s("consentVersion"), s("consentAt"), s("onboardedAt"),
                o.optJSONObject("deviceProfile")?.let(InterpretDeviceProfile::from))
        }
    }
}

internal data class InterpretGuestInvite(val inviteId: String, val url: String, val expiresAt: String) {
    companion object {
        fun from(o: JSONObject): InterpretGuestInvite { InterpretWire.id(o.getString("inviteId")); return InterpretGuestInvite(o.getString("inviteId"), o.getString("url"), o.getString("expiresAt")) }
    }
}
internal data class InterpretGuestJoin(val inviteId: String, val secret: String, val clientNonce: String, val consentVersion: String, val language: String) {
    init { InterpretWire.id(inviteId); InterpretWire.language(language) }
    fun toJson(): JSONObject = JSONObject().put("inviteId", inviteId).put("secret", secret).put("clientNonce", clientNonce).put("consentVersion", consentVersion).put("language", language)
}
internal data class InterpretGuestLimits(val maxTurns: Int, val maxSeconds: Int, val maxSpendMicrousd: Long)
internal data class InterpretGuestJoined(val guestToken: String, val sessionId: String, val track: String, val expiresAt: String, val limits: InterpretGuestLimits) {
    companion object {
        fun from(o: JSONObject): InterpretGuestJoined {
            InterpretWire.id(o.getString("sessionId")); require(o.getString("track") == "b") { "provider-protocol-error: Guest track must be b." }
            val l = o.getJSONObject("limits")
            return InterpretGuestJoined(o.getString("guestToken"), o.getString("sessionId"), "b", o.getString("expiresAt"), InterpretGuestLimits(l.getInt("maxTurns"), l.getInt("maxSeconds"), l.getLong("maxSpendMicrousd")))
        }
    }
}

internal data class InterpretSetupStatus(val items: Map<InterpretSetupItem, Boolean>) {
    val complete: Boolean get() = items.size == InterpretSetupItem.entries.size && items.values.all { it }
    companion object {
        fun from(o: JSONObject): InterpretSetupStatus {
            val items = o.getJSONObject("items")
            return InterpretSetupStatus(InterpretSetupItem.entries.associateWith { item ->
                when (val v = items.getString(item.wire)) { "done" -> true; "missing" -> false; else -> throw IllegalArgumentException("provider-protocol-error: Unknown Interpret value.") }
            })
        }
    }
}
internal data class InterpretStaffInviteRequest(val email: String, val role: InterpretStaffInviteRole) {
    fun toJson(): JSONObject = JSONObject().put("email", email).put("role", role.wire)
}

/** docs/interpret-wizard-prompts.v1.json: promptId -> language -> entry. */
internal data class InterpretWizardPrompt(val text: String, val audio: String?, val reviewed: Boolean, val reviewer: String?)
internal object InterpretWizardPrompts {
    fun parse(json: String): Map<String, Map<String, InterpretWizardPrompt>> {
        val root = JSONObject(json); val out = LinkedHashMap<String, Map<String, InterpretWizardPrompt>>()
        for (promptId in root.keys()) {
            val byLanguage = root.getJSONObject(promptId); val entries = LinkedHashMap<String, InterpretWizardPrompt>()
            for (language in byLanguage.keys()) {
                InterpretWire.language(language)
                val e = byLanguage.getJSONObject(language)
                val review = e.getString("review"); require(review == "unreviewed" || review == "reviewed") { "provider-protocol-error: Unknown Interpret value." }
                entries[language] = InterpretWizardPrompt(e.getString("text"), if (e.isNull("audio")) null else e.getString("audio"), review == "reviewed", if (e.has("reviewer") && !e.isNull("reviewer")) e.getString("reviewer") else null)
            }
            out[promptId] = entries
        }
        return out
    }
}
