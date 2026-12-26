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
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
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
import com.allternit.feature.chat.personProof
import kotlinx.coroutines.launch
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
 *   PUT|DELETE /api/v1/agents/:id/secrets/:key             a bot key's value (write only)
 */

/** Whether a key (not a login) may be set looser than Ask. The person confirms [VAULT_KEY_WARNING] first. */
const val VAULT_KEYS_MAY_LOOSEN = true
const val VAULT_LOGIN_WARNING = "Text the bot reads, like a web page or an email, could trick it into misusing this login. If it can run commands on its computer, it could also read the password."
const val VAULT_KEY_WARNING = "Text the bot reads, like a web page or an email, could trick it into giving this key away. A key it already has can't be taken back in that session."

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
    /** A key nobody chose a rule for: the bot doesn't get it until someone does. */
    val beforeRules: Boolean get() = source == "before_rules"

    /** A save whose outcome couldn't be read back ([withUnknownRule]). */
    val unknown: Boolean get() = source == "unknown"

    /** A looser rule the computer can't apply yet: every use still asks. */
    val stillAsks: Boolean get() = !beforeRules && rule != null && rule != VaultRule.Ask && !enforced
    val label: String get() = if (unknown) "Unknown" else if (beforeRules) "No rule yet" else if (stillAsks) "Still asks" else (rule ?: VaultRule.Ask).label

    /** The second line under the bot's name, or null. */
    fun note(context: Context): String? = when {
        unknown -> "Couldn't check this rule. Pick one to set it."
        beforeRules -> "No rule yet. The bot doesn't get this key until you choose."
        stillAsks -> "Still asks each time. This computer can't confirm the page yet."
        rule == VaultRule.Day && until > 0 -> "Until " + DateUtils.formatDateTime(context, until, DateUtils.FORMAT_SHOW_TIME or DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_ABBREV_ALL)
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
        val now = bot.rule ?: VaultRule.Ask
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

/** The list with one bot's rule on one item marked unknown: it may or may not have changed. */
fun List<VaultItem>.withUnknownRule(itemId: String, botId: String): List<VaultItem> = map { item ->
    if (item.id != itemId) item
    else item.copy(bots = item.bots.map { if (it.id == botId) it.copy(rule = null, source = "unknown", until = 0, enforced = true) else it })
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
        val saved = item.savedName
        val bot = item.bots.firstOrNull()
        val path = when {
            saved != null -> "/api/aci/credentials/${LibraryNet.escape(saved)}"
            bot != null -> "/api/v1/agents/${LibraryNet.escape(bot.id)}/secrets/${LibraryNet.escape(item.name)}"
            else -> return "Couldn't find the bot this key belongs to. Go back and try again."
        }
        val r = backend.runtimeJson("DELETE", path)
        // Already removed, here or on another device.
        return if (r is RuntimeCall.Http && r.status == 404) null else fail(r, "remove it")
    }

    private suspend fun write(backend: ChatBackend, method: String, path: String, body: JsonElement, proof: Boolean = false): RuntimeCall {
        return backend.runtimeJson(method, path, body.toString(), headers = if (proof) personProof() else emptyMap())
    }

    private fun fail(r: RuntimeCall, doing: String): String? = when (r) {
        is RuntimeCall.Ok -> null
        RuntimeCall.NoComputer -> "Connect a computer to $doing."
        is RuntimeCall.Failed -> r.message
        is RuntimeCall.Http -> when {
            r.status == 403 && r.code == "person_required" -> "Only you can change this. Sign out, sign in again, then retry."
            r.status == 409 && r.code == "site_required" -> "Add its website first. A looser rule only works on that site."
            r.status == 409 && r.code == "duplicate_name" -> "That name is already saved. Open it to replace the password."
            r.status == 401 -> "Sign in to $doing."
            r.status == 404 && r.code == "not_found" -> "It is no longer saved on this computer."
            r.status == 400 && r.code == "invalid_rule" -> "This computer doesn't know that rule. Update Allternit on it, then try again."
            r.status == 400 && r.code == "invalid_value" -> "That can't be saved. Check for extra lines, odd characters or very long text, then try again."
            r.status == 400 && r.code == "read_only" -> "Apps are managed in Connections."
            r.status == 404 || r.status == 405 -> "Update Allternit on this computer to $doing."
            r.status == 503 && r.code == "encryption_unavailable" -> "This computer can't encrypt it, so nothing was saved. Update Allternit on it, then try again."
            else -> "Couldn't $doing. Try again."
        }
    }
}

/**
 * The bot's rule: a button that opens the choices, or plain text when there is nothing to change. [onSaved] reads the
 * list again after a save, also a failed one: the computer may have saved the rule before its answer was lost. A page
 * that can't read it back shows this bot's rule as unknown.
 */
@Composable
fun VaultRuleControl(item: VaultItem, bot: VaultBot, backend: ChatBackend, onError: (String?) -> Unit, onSaved: () -> Unit) {
    val c = AllternitTheme.colors
    val scope = rememberCoroutineScope()
    var open by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    // A looser rule, waiting for the person to read the warning.
    var asking by remember { mutableStateOf<VaultRule?>(null) }
    val current = if (bot.beforeRules || bot.unknown) null else bot.rule ?: VaultRule.Ask
    val choices = item.choices(bot)
    if (choices.all { it == current }) {
        Text(bot.label, color = c.textSecondary, fontSize = 14.sp)
        return
    }
    fun save(rule: VaultRule) {
        busy = true
        scope.launch {
            val error = VaultApi.setRule(backend, item, bot.id, rule)
            busy = false
            onError(error)
            onSaved()
        }
    }
    asking?.let { rule ->
        AlertDialog(
            onDismissRequest = { asking = null },
            title = { Text("Give ${bot.name} this ${if (item.isKey) "key" else "login"} without asking?", color = c.textPrimary, fontSize = 17.sp, fontWeight = FontWeight.SemiBold) },
            text = { Text(if (item.isKey) VAULT_KEY_WARNING else VAULT_LOGIN_WARNING, color = c.textSecondary, fontSize = 14.sp) },
            containerColor = c.bgPrimary,
            confirmButton = {
                TextButton(onClick = { asking = null; save(rule) }, modifier = Modifier.heightIn(min = 48.dp).testTag("vaultKeyWarningAllow")) {
                    Text(if (rule == VaultRule.Day) "Allow for a day" else "Always allow", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                }
            },
            dismissButton = {
                TextButton(onClick = { asking = null }, modifier = Modifier.heightIn(min = 48.dp).testTag("vaultKeyWarningCancel")) { Text("Cancel", color = c.textPrimary, fontSize = 15.sp) }
            },
        )
    }
    Box {
        Row(
            Modifier.heightIn(min = 48.dp).clip(RoundedCornerShape(12.dp)).background(c.fillNeutral).border(1.dp, c.borderSubtle, RoundedCornerShape(12.dp))
                .clickable(enabled = !busy, role = Role.Button) { open = true }
                .semantics { contentDescription = "Rule for ${bot.name}: ${bot.label}" }
                .padding(horizontal = 12.dp).testTag("vaultRule_${bot.id}"),
            verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(if (busy) "Saving…" else if (bot.beforeRules || bot.unknown) "Choose" else bot.label, color = c.textPrimary, fontSize = 14.sp, maxLines = 1)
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
                        // Always to a day is tighter, so only a looser rule warns.
                        if (rule != VaultRule.Ask && current != VaultRule.Always) asking = rule else save(rule)
                    },
                )
            }
        }
    }
}
