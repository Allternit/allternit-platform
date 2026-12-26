package com.allternit.phonelink

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.provider.Telephony
import java.net.URL
import java.util.Base64
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec
import javax.net.ssl.HttpsURLConnection
import org.json.JSONObject

/** One encrypted envelope per webhook. Bind to a pairing, never to a display name. */
internal object SmsRules {
    private val box = KeystoreSealer("phonelink_sms_rules_v1")
    private fun prefs(c: Context) = c.getSharedPreferences("sms_rules", Context.MODE_PRIVATE)
    private fun mac(key: String, bytes: ByteArray) = Mac.getInstance("HmacSHA256").run {
        init(SecretKeySpec(key.toByteArray(), "HmacSHA256"))
        doFinal(bytes).joinToString("") { "%02x".format(it) }
    }

    fun save(c: Context, session: String, address: String, secret: String, from: String, keyword: String) {
        require(address.matches(Regex("https://api[.]allternit[.]com/channels/in/[a-f0-9]{64}")))
        require(secret.matches(Regex("whsec_[a-f0-9]{64}")))
        require(from.matches(Regex("[+][1-9][0-9]{6,14}")))
        require(keyword.length <= 100)
        val id = "rule_" + mac(secret, address.toByteArray())
        require(prefs(c).contains(id) || rules(c).size < 5)
        val rule = JSONObject().put("session", session).put("address", address).put("secret", secret)
            .put("from", from).put("keyword", keyword)
        val sealed = Base64.getEncoder().encodeToString(box.seal(rule.toString().toByteArray()))
        check(prefs(c).edit().putString(id, sealed).remove("status_$id").commit())
    }

    fun rules(c: Context) = prefs(c).all.keys.filter { it.startsWith("rule_") }.associateWith { id ->
        runCatching {
            val data = Base64.getDecoder().decode(prefs(c).getString(id, "")!!)
            JSONObject(String(box.open(data), Charsets.UTF_8))
        }.getOrNull()
    }
    fun status(c: Context, id: String) = prefs(c).getString("status_$id", "Waiting for a match")
    fun remove(c: Context, id: String) = prefs(c).edit().remove(id).remove("status_$id").commit()

    fun deliver(c: Context, id: String, rule: JSONObject, fingerprint: ByteArray) {
        if (!ServerController.isRunning || ServerController.auth.activeSessions.none { it.id == rule.getString("session") }) return
        if (rules(c)[id]?.toString() != rule.toString()) return
        val key = rule.getString("secret")
        val bytes = JSONObject().put("event", "sms.received").put("id", mac(key, fingerprint))
            .put("time", System.currentTimeMillis() / 1000).toString().toByteArray()
        val status = runCatching {
            val conn = URL(rule.getString("address")).openConnection() as HttpsURLConnection
            try {
                conn.instanceFollowRedirects = false
                conn.connectTimeout = 3000
                conn.readTimeout = 3500
                conn.requestMethod = "POST"
                conn.doOutput = true
                conn.setRequestProperty("Content-Type", "application/json")
                conn.setRequestProperty("X-Allternit-Signature", mac(key, bytes))
                conn.outputStream.use { it.write(bytes) }
                if (conn.responseCode in 200..299) "Relayed · check Webhooks for the result"
                else "Relay refused · check address and rule"
            } finally { conn.disconnect() }
        }.getOrDefault("Offline · missed event. Check connection and send another text.")
        prefs(c).edit().putString("status_$id", status).apply()
    }
}

class SmsRuleReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action != Telephony.Sms.Intents.SMS_RECEIVED_ACTION || !ServerController.isRunning) return
        val parts = Telephony.Sms.Intents.getMessagesFromIntent(intent) ?: return
        val from = parts.firstOrNull()?.originatingAddress ?: return
        if (parts.any { it.originatingAddress != from || it.messageBody == null }) return
        val pending = goAsync()
        kotlin.concurrent.thread {
            try {
                val text = parts.joinToString("") { it.messageBody }.trim()
                val fingerprint = "$from|${parts.first().timestampMillis}|$text".toByteArray()
                val matches = SmsRules.rules(context).mapNotNull { (id, rule) ->
                    if (rule == null || rule.getString("from") != from) return@mapNotNull null
                    val keyword = rule.getString("keyword")
                    if (keyword.isNotEmpty() && text != keyword) return@mapNotNull null
                    kotlin.concurrent.thread { runCatching { SmsRules.deliver(context, id, rule, fingerprint) } }
                }
                matches.forEach { it.join() }
            } finally { pending.finish() }
        }
    }
}
