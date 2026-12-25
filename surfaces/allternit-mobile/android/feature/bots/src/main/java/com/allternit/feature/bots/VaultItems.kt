package com.allternit.feature.bots

import android.content.Context
import android.text.format.DateUtils
import androidx.compose.foundation.clickable
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.auth.AllternitAuth
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.artifacts.LibraryNet
import com.allternit.feature.artifacts.bool
import com.allternit.feature.artifacts.list
import com.allternit.feature.artifacts.listUnder
import com.allternit.feature.artifacts.obj
import com.allternit.feature.artifacts.parseTime
import com.allternit.feature.artifacts.str
import com.allternit.feature.chat.ChatBackend
import com.allternit.feature.chat.RuntimeCall
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import com.allternit.core.design.R as DesignR

/*
 * Vault: the logins, keys and app access bots on the selected computer can use, and a rule per bot. Shared by
 * Settings › Vault (:feature:settings VaultPage.kt) and the bot's "Can use" page (BotSettingsHub.kt).
 *   GET   /api/v1/vault/items                              no answer ever carries a value
 *   PUT   /api/v1/vault/items/:kind/:id/rules/:botId       {rule}
 *   PATCH /api/v1/vault/items/:kind/:id                    {username?, hint?, site?}
 *   POST|PUT|DELETE /api/aci/credentials[/:name]           a login's value (write only)
 *   PUT   /api/v1/agents/:id/secrets/:key                  a bot key's value (write only)
 */

/**
 * Whether a key (not a login) may be set looser than Ask. Off: an open owner decision. A bot that has been handed a
 * key keeps it for the session, so a looser rule on a key gives away more than one on a login.
 */
const val VAULT_KEYS_MAY_LOOSEN = false

/** What a rule covers, on every Vault screen. */
const val VAULT_RULE_SCOPE = "A rule covers only using the login or key. Sending a text, call, email or post always asks you, whatever the rule."

enum class VaultRule(val wire: String, val label: String) {
    Ask("ask", "Ask"),
    Day("day", "Allow for a day"),
    Always("always", "Always");

    companion object {
        fun of(wire: String?): VaultRule? = entries.firstOrNull { it.wire == wire }
    }
}

data class VaultBot(val id: String, val name: String, val rule: VaultRule?, val source: String?, val until: Long, val enforced: Boolean) {
    /** A key the bot had before rules existed: it is used as before until someone picks a rule. */
    val beforeRules: Boolean get() = source == "before_rules"
    val label: String get() = if (beforeRules) "Set before rules" else (rule ?: VaultRule.Ask).label

    /** The second line under the bot's name, or null. */
    fun note(context: Context): String? = when {
        beforeRules -> "Used without asking, as before. Pick Ask to change that."
        rule == VaultRule.Day && until > 0 -> "Until " + DateUtils.formatDateTime(context, until, DateUtils.FORMAT_SHOW_TIME or DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_ABBREV_ALL)
        rule != null && rule != VaultRule.Ask && !enforced -> "May still ask, when your computer can't tell which bot is acting."
        else -> null
    }
}

data class VaultItem(
    val id: String, val kind: String, val name: String, val username: String?, val site: String?, val hint: String?,
    val lastUsedAt: Long, val canLoosen: Boolean, val bots: List<VaultBot>,
) {
    val isKey: Boolean get() = kind == "key"
    val isApp: Boolean get() = kind == "app"

    /** The name in the credential store, for an item saved there (`saved:<name>`). */
    val savedName: String? get() = id.takeIf { it.startsWith("saved:") }?.removePrefix("saved:")
    val title: String get() = if (kind == "login") site ?: name else name

    /** The rules this bot can be moved to. Tightening is always there; loosening only when the item allows it. */
    fun choices(bot: VaultBot): List<VaultRule> {
        if (isApp) return emptyList()
        if (isKey && !VAULT_KEYS_MAY_LOOSEN) return listOf(VaultRule.Ask)
        if (canLoosen) return VaultRule.entries
        val now = if (bot.beforeRules) VaultRule.Always else bot.rule ?: VaultRule.Ask
        return VaultRule.entries.filter { it <= now }
    }

    companion object {
        fun parse(o: JsonObject): VaultItem? = VaultItem(
            id = o.str("id") ?: return null, kind = o.str("kind") ?: return null, name = o.str("name") ?: return null,
            username = o.str("username")?.ifBlank { null }, site = o.str("site")?.ifBlank { null }, hint = o.str("hint")?.ifBlank { null },
            lastUsedAt = parseTime(o.str("last_used_at")), canLoosen = o.bool("can_loosen") == true,
            bots = o.list("bots").mapNotNull { b ->
                VaultBot(b.str("bot_id") ?: return@mapNotNull null, b.str("name") ?: "Bot", VaultRule.of(b.str("rule")), b.str("rule_source"), parseTime(b.str("until")), b.bool("enforced") != false)
            },
        )
    }
}

/** Where a Vault read stands. [OldComputer] is a 404: the selected computer's Allternit has no Vault yet. */
sealed interface VaultLoad<out T> {
    data object Loading : VaultLoad<Nothing>
    data class Ready<T>(val value: T) : VaultLoad<T>
    data object SignedOut : VaultLoad<Nothing>
    data object NoComputer : VaultLoad<Nothing>
    data object OldComputer : VaultLoad<Nothing>
    data class Failed(val message: String) : VaultLoad<Nothing>
}

/** The Vault calls, all through the selected computer. Values go up and never come back; nothing here logs or stores one. */
object VaultApi {
    private fun path(item: VaultItem) = "/api/v1/vault/items/${LibraryNet.escape(item.kind)}/${LibraryNet.escape(item.id)}"

    suspend fun items(backend: ChatBackend): VaultLoad<List<VaultItem>> = when (val r = backend.runtimeJson("GET", "/api/v1/vault/items")) {
        is RuntimeCall.Ok -> VaultLoad.Ready(r.body.listUnder("items").mapNotNull(VaultItem::parse))
        RuntimeCall.NoComputer -> VaultLoad.NoComputer
        is RuntimeCall.Http -> when (r.status) {
            401 -> VaultLoad.SignedOut
            404 -> VaultLoad.OldComputer
            else -> VaultLoad.Failed(r.message ?: "Your computer couldn't list what is saved. Try again.")
        }
        is RuntimeCall.Failed -> VaultLoad.Failed(r.message)
    }

    /** The bots a new key can belong to. */
    suspend fun bots(backend: ChatBackend): List<BotRecord>? =
        (backend.runtimeJson("GET", "/api/v1/agents") as? RuntimeCall.Ok)?.body?.listUnder("agents")?.map { BotRecord(it) }?.filter { it.id.isNotEmpty() }

    /** Null when it saved, else the line to show. The tap that calls this is the person's own act, so it carries their proof. */
    suspend fun setRule(backend: ChatBackend, item: VaultItem, botId: String, rule: VaultRule): String? =
        fail(write(backend, "PUT", "${path(item)}/rules/${LibraryNet.escape(botId)}", buildJsonObject { put("rule", rule.wire) }, proof = true), "change the rule")

    suspend fun setDetails(backend: ChatBackend, item: VaultItem, username: String?, hint: String?, site: String?): String? =
        fail(write(backend, "PATCH", path(item), buildJsonObject {
            username?.let { put("username", it) }
            hint?.let { put("hint", it) }
            site?.let { put("site", it) }
        }, proof = true), "save the details")

    suspend fun addLogin(backend: ChatBackend, name: String, site: String, password: String): String? =
        fail(write(backend, "POST", "/api/aci/credentials", buildJsonObject { put("name", name); put("type", "env"); put("value", password); put("bind", site) }), "save the login")

    suspend fun setBotKey(backend: ChatBackend, botId: String, key: String, value: String, hint: String?): String? =
        fail(write(backend, "PUT", "/api/v1/agents/${LibraryNet.escape(botId)}/secrets/${LibraryNet.escape(key)}", buildJsonObject {
            put("value", value)
            hint?.let { put("description", it) }
        }), "save the key")

    /** A new value for a saved item. The store wants its type back, so it is read first; the read carries no value. */
    suspend fun replace(backend: ChatBackend, item: VaultItem, value: String): String? {
        val saved = item.savedName
        if (saved == null) {
            val bot = item.bots.firstOrNull() ?: return "Couldn't find the bot this key belongs to. Go back and try again."
            return setBotKey(backend, bot.id, item.name, value, null)
        }
        val at = "/api/aci/credentials/${LibraryNet.escape(saved)}"
        val now = backend.runtimeJson("GET", at)
        val type = (now as? RuntimeCall.Ok)?.body?.obj?.let { (it["credential"] as? JsonObject).str("credential_type") }
            ?: return fail(now, "replace it") ?: "Couldn't replace it. Try again."
        return fail(write(backend, "PUT", at, buildJsonObject { put("type", type); put("value", value) }), "replace it")
    }

    suspend fun remove(backend: ChatBackend, item: VaultItem): String? {
        val saved = item.savedName ?: return "This key can't be removed here."
        return fail(backend.runtimeJson("DELETE", "/api/aci/credentials/${LibraryNet.escape(saved)}"), "remove it")
    }

    private suspend fun write(backend: ChatBackend, method: String, path: String, body: JsonElement, proof: Boolean = false): RuntimeCall {
        val token = if (proof) withContext(Dispatchers.IO) { AllternitAuth.tokenProvider.bearerToken() } else null
        return backend.runtimeJson(method, path, body.toString(), headers = if (token.isNullOrEmpty()) emptyMap() else mapOf("x-allternit-human-proof" to token))
    }

    private fun fail(r: RuntimeCall, doing: String): String? = when (r) {
        is RuntimeCall.Ok -> null
        RuntimeCall.NoComputer -> "Connect a computer to $doing."
        is RuntimeCall.Failed -> r.message
        is RuntimeCall.Http -> when {
            r.status == 403 && r.code == "person_required" -> "Only you can allow more. Sign out, sign in again, then retry."
            r.status == 409 && r.code == "site_required" -> "Add its website first. A looser rule only works on that site."
            r.status == 409 && r.code == "duplicate_name" -> "That name is already saved. Open it to replace the password."
            r.status == 401 -> "Sign in to $doing."
            r.status == 404 && r.code == "not_found" -> "It is no longer saved on this computer."
            r.status == 404 -> "Update Allternit on this computer to $doing."
            r.status == 503 && r.code == "encryption_unavailable" -> "This computer can't encrypt what you save yet. Update Allternit on it, then try again."
            else -> "Couldn't $doing. Try again."
        }
    }
}

/** The bot's rule: a button that opens the choices, or plain text when there is nothing to change. */
@Composable
fun VaultRuleControl(item: VaultItem, bot: VaultBot, backend: ChatBackend, onError: (String?) -> Unit, onSaved: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var open by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    val current = if (bot.beforeRules) null else bot.rule ?: VaultRule.Ask
    val choices = item.choices(bot)
    if (choices.all { it == current }) {
        Text(bot.label, color = c.textSecondary, fontSize = 14.sp)
        return
    }
    Box {
        Row(
            Modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).border(1.dp, c.borderSubtle, RoundedCornerShape(12.dp))
                .clickable(enabled = !busy, role = Role.Button) { open = true }
                .semantics { contentDescription = "Rule for ${bot.name}: ${bot.label}" }
                .padding(horizontal = 12.dp).testTag("vaultRule_${bot.id}"),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(if (busy) "Saving…" else bot.label, color = c.textPrimary, fontSize = 14.sp, maxLines = 1)
            Icon(painterResource(DesignR.drawable.ph_caret_down), null, tint = c.textSecondary, modifier = Modifier.size(12.dp))
        }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }, containerColor = c.bgPrimary) {
            choices.forEach { rule ->
                DropdownMenuItem(
                    text = { Text(rule.label, color = c.textPrimary, fontSize = 15.sp) },
                    trailingIcon = if (rule == current) ({ Icon(painterResource(DesignR.drawable.ph_check), "Selected", tint = c.textPrimary, modifier = Modifier.size(16.dp)) }) else null,
                    modifier = Modifier.testTag("vaultRule_${rule.wire}"),
                    onClick = {
                        open = false
                        if (rule == current) return@DropdownMenuItem
                        busy = true
                        scope.launch {
                            val error = VaultApi.setRule(backend, item, bot.id, rule)
                            busy = false
                            onError(error)
                            if (error == null) onSaved()
                        }
                    },
                )
            }
        }
    }
}
