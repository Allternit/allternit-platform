package com.allternit.feature.settings

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.EmptyArtKind
import com.allternit.core.design.HoldButton
import com.allternit.feature.artifacts.LibrarySheet
import com.allternit.feature.artifacts.LibrarySheetAction
import com.allternit.feature.artifacts.relativeTime
import com.allternit.feature.bots.BotRecord
import com.allternit.feature.bots.VAULT_RULE_SCOPE
import com.allternit.feature.bots.VaultApi
import com.allternit.feature.bots.VaultItem
import com.allternit.feature.bots.VaultLoad
import com.allternit.feature.bots.VaultRule
import com.allternit.feature.bots.VaultRuleControl
import com.allternit.feature.bots.withUnknownRule
import kotlinx.coroutines.launch
import com.allternit.core.design.R as DesignR

private val VAULT_KINDS = listOf("login", "key", "app")

/** Settings › Vault: logins, keys and app access on the selected computer, with a rule per bot (web VaultView.tsx). */
@Composable
internal fun VaultPage(host: SettingsHost, back: () -> Unit, push: (String) -> Unit) {
    var tab by remember { mutableIntStateOf(0) }
    var load by remember { mutableStateOf<VaultLoad<List<VaultItem>>>(VaultLoad.Loading) }
    var tick by remember { mutableIntStateOf(0) }
    var stale by remember { mutableStateOf<String?>(null) }
    var openId by remember { mutableStateOf<String?>(null) }
    var adding by remember { mutableStateOf(false) }
    // The item and bot whose rule was just sent; read back on the next load.
    var sentRule by remember { mutableStateOf<Pair<String, String>?>(null) }
    LaunchedEffect(tick) {
        val next = if (host.account == null) VaultLoad.SignedOut else VaultApi.items(host.backend)
        val shown = load
        // A failed refresh keeps the list on screen and says so.
        if (shown is VaultLoad.Ready && next is VaultLoad.Failed) {
            stale = next.message
            sentRule?.let { (item, bot) -> load = VaultLoad.Ready(shown.value.withUnknownRule(item, bot)) }
        } else { load = next; stale = null }
        sentRule = null
    }
    val items = (load as? VaultLoad.Ready)?.value
    val kind = VAULT_KINDS[tab]

    SPage("Vault", "settingsVault", onBack = back) {
        SNote("Logins and keys your bots can use. A saved password or key is never shown again. This list belongs to the computer you have selected.")
        when (val l = load) {
            is VaultLoad.Ready -> Unit
            VaultLoad.SignedOut -> StateBox("Sign in to see your vault", "Logins and keys are saved to your account on your computer.", null, null, EmptyArtKind.Key)
            VaultLoad.NoComputer -> StateBox("No computer connected", "Logins and keys are saved on a computer. Connect one to add them.", if (host.openComputers != null) "Add a computer" else null, host.openComputers, EmptyArtKind.Key)
            VaultLoad.OldComputer -> StateBox("Update this computer", "The selected computer's Allternit doesn't have Vault yet. Update it, then try again.", "Try again", { load = VaultLoad.Loading; tick++ }, EmptyArtKind.Key)
            else -> LoadView(if (l is VaultLoad.Failed) Load.Failed(l.message) else Load.Loading, retry = { load = VaultLoad.Loading; tick++ }, doing = "load your vault") { _: Unit -> }
        }
        if (items != null) {
            Row(Modifier.fillMaxWidth().padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                SSegmented(listOf("Logins", "Keys", "App access"), tab, "vaultTabs") { tab = it }
                Spacer(Modifier.weight(1f))
                if (kind != "app") SButton("Add", "vaultAdd") { adding = true }
            }
            SError(stale)
            val shown = items.filter { it.kind == kind }
            if (shown.isEmpty()) when (kind) {
                "login" -> StateBox("No logins yet", "Add one and your bots can sign in to that site for you, when you allow it.", "Add a login", { adding = true }, EmptyArtKind.Key)
                "key" -> StateBox("No keys yet", "Add an API key for a bot to use in its work.", "Add a key", { adding = true }, EmptyArtKind.Key)
                else -> StateBox("No apps connected", "Apps you connect show up here with the bots that can use them.", "Open Connections", { push("subscriptions") }, EmptyArtKind.Apps)
            } else SCard {
                shown.forEachIndexed { i, item ->
                    if (i > 0) SDivider()
                    if (item.isApp) SRow(item.title, "vaultApp_${item.id}", detail = appLine(item), logoName = item.name, onClick = { push("subscriptions") })
                    else SRow(item.title, "vaultItem_${item.id}", icon = if (item.isKey) DesignR.drawable.ph_key else DesignR.drawable.ph_globe, detail = itemLine(item), value = ruleLine(item), onClick = { openId = item.id })
                }
            }
            SNote(if (kind == "app") "What a bot may do in an app is set in Connections." else VAULT_RULE_SCOPE)
        }
    }

    val open = items?.firstOrNull { it.id == openId }
    if (open != null) VaultItemSheet(host, open, onDismiss = { openId = null }, onRule = { bot -> sentRule = open.id to bot; tick++ }, onChanged = { tick++ })
    if (adding && items != null) {
        if (kind == "key") AddKeySheet(host, items, onDismiss = { adding = false }) { tick++ }
        else AddLoginSheet(host, items, onDismiss = { adding = false }) { tick++ }
    }
}

private fun usedLine(item: VaultItem): String = if (item.lastUsedAt > 0) "used ${relativeTime(item.lastUsedAt).lowercase()}" else "not used yet"

private fun itemLine(item: VaultItem): String = listOfNotNull(if (item.isKey) item.hint else item.username, usedLine(item)).joinToString(" · ")

private fun appLine(item: VaultItem): String = if (item.bots.isEmpty()) "No bot uses it yet" else item.bots.joinToString(", ") { it.name }

/** One rule when every bot has the same one, else "By bot". */
private fun ruleLine(item: VaultItem): String? = item.bots.map { it.label }.distinct().let { if (it.size > 1) "By bot" else it.firstOrNull() }

/** A value being typed: dots only, no suggestions, held in memory until it is sent. */
@Composable
private fun SecretField(label: String, value: String, tag: String, enabled: Boolean, onChange: (String) -> Unit) = OutlinedTextField(
    value = value, onValueChange = onChange, label = { Text(label) }, singleLine = true, enabled = enabled,
    visualTransformation = PasswordVisualTransformation(),
    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false),
    modifier = Modifier.fillMaxWidth().testTag(tag),
)

@Composable
private fun SheetColumn(content: @Composable androidx.compose.foundation.layout.ColumnScope.() -> Unit) =
    Column(Modifier.fillMaxWidth().imePadding().verticalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp), content = content)

@Composable
private fun VaultItemSheet(host: SettingsHost, item: VaultItem, onDismiss: () -> Unit, onRule: (String) -> Unit, onChanged: () -> Unit) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var error by remember(item.id) { mutableStateOf<String?>(null) }
    var done by remember(item.id) { mutableStateOf<String?>(null) }
    var busy by remember(item.id) { mutableStateOf(false) }
    var site by remember(item.id, item.site) { mutableStateOf(item.site.orEmpty()) }
    var username by remember(item.id, item.username) { mutableStateOf(item.username.orEmpty()) }
    var hint by remember(item.id, item.hint) { mutableStateOf(item.hint.orEmpty()) }
    var value by remember(item.id) { mutableStateOf("") }
    var removeAsked by remember(item.id) { mutableStateOf(false) }
    val word = if (item.isKey) "key" else "password"

    fun run(said: String, call: suspend () -> String?, after: () -> Unit = {}) {
        busy = true; error = null; done = null
        scope.launch {
            val e = call()
            busy = false
            if (e != null) error = e else { done = said; after(); onChanged() }
        }
    }

    LibrarySheet(title = item.title, testTag = "vaultItemSheet", onDismiss = onDismiss, trailing = LibrarySheetAction("Done", bold = true, onClick = onDismiss)) {
        SheetColumn {
            SLabel("Bots")
            if (item.bots.isEmpty()) SNote("No bot can use this yet.")
            item.bots.forEach { bot ->
                Row(Modifier.fillMaxWidth().heightIn(min = 52.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    Column(Modifier.weight(1f)) {
                        com.allternit.core.design.BotNameText(bot.name, color = c.textPrimary, fontSize = 16.sp)
                        bot.note(context)?.let { Text(it, color = c.textSecondary, fontSize = 13.sp, lineHeight = 18.sp) }
                    }
                    VaultRuleControl(item, bot, host.backend, onError = { error = it; done = null }, onSaved = { onRule(bot.id) })
                }
            }
            SError(error)
            done?.let { SNote(it) }
            SNote(VAULT_RULE_SCOPE)
            if (item.isKey) SNote("Once a bot has been given a key, it can't be taken back until that session ends.")
            else if (item.site == null) SNote("Add its website to allow more than Ask.")

            SLabel("Details")
            if (!item.isKey) {
                SField("Website", site, "vaultSite", { site = it }, enabled = !busy)
                SField("Email or username", username, "vaultUsername", { username = it }, enabled = !busy)
            }
            SField("When should bots use it?", hint, "vaultHint", { hint = it }, enabled = !busy)
            if (!item.isKey) SNote("Changing the website sets every bot back to Ask.")
            val newSite = vaultSite(site)
            val siteChanged = !item.isKey && site.trim() != item.site.orEmpty()
            if (siteChanged && newSite == null) SNote("Enter a website like example.com.")
            val changed = siteChanged || username.trim() != item.username.orEmpty() || hint.trim() != item.hint.orEmpty()
            SButton("Save details", "vaultSaveDetails", enabled = changed && !busy && (!siteChanged || newSite != null)) {
                run("Saved.", {
                    VaultApi.setDetails(
                        host.backend, item,
                        username = username.trim().takeIf { it != item.username.orEmpty() }, hint = hint.trim().takeIf { it != item.hint.orEmpty() },
                        site = newSite.takeIf { siteChanged },
                    )
                })
            }

            SLabel("Replace the $word")
            SecretField("New $word", value, "vaultReplaceValue", !busy) { value = it }
            SNote("You can replace it, but not view it.")
            SButton("Replace", "vaultReplace", enabled = value.isNotEmpty() && !busy) {
                run("Replaced.", { VaultApi.replace(host.backend, item, value) }) { value = "" }
            }

            if (item.savedName != null) {
                SLabel("Remove")
                HoldButton("Hold to remove · can't undo", "vaultRemove", danger = true, enabled = !busy, deferDelete = false) {
                    run("Removed.", { VaultApi.remove(host.backend, item) }, onDismiss)
                }
            } else if (item.isKey) {
                SLabel("Remove")
                SButton("Remove key", "vaultRemoveKey", enabled = !busy) { removeAsked = true }
            }
            Spacer(Modifier.padding(bottom = 16.dp))
        }
    }
    if (removeAsked) androidx.compose.material3.AlertDialog(
        onDismissRequest = { removeAsked = false },
        title = { Text("Remove ${item.name}?", color = c.textPrimary, fontSize = 17.sp, fontWeight = androidx.compose.ui.text.font.FontWeight.SemiBold) },
        text = { Text("The bot won't get it again. A bot that already has it keeps it until its session ends. To be safe, also make a new key at the service that issued it.", color = c.textSecondary, fontSize = 14.sp) },
        containerColor = c.bgPrimary,
        confirmButton = {
            HoldButton("Hold to remove · can't undo", "vaultRemoveKeyConfirm", danger = true, deferDelete = false) {
                removeAsked = false
                run("Removed.", { VaultApi.remove(host.backend, item) }, onDismiss)
            }
        },
        dismissButton = {
            androidx.compose.material3.TextButton(onClick = { removeAsked = false }, modifier = Modifier.heightIn(min = 48.dp).testTag("vaultRemoveKeyCancel")) { Text("Cancel", color = c.textPrimary, fontSize = 15.sp) }
        },
    )
}

/** "https://www.Figma.com/login" → "www.figma.com"; null when it isn't a website. */
internal fun vaultSite(typed: String): String? {
    val host = typed.trim().lowercase().substringAfter("://").substringBefore('/').substringBefore('?').substringBefore('#')
    return host.takeIf { it.length <= 60 && Regex("[a-z0-9]([a-z0-9-]*[a-z0-9])?(\\.[a-z0-9]([a-z0-9-]*[a-z0-9])?)+").matches(it) }
}

@Composable
private fun AddLoginSheet(host: SettingsHost, items: List<VaultItem>, onDismiss: () -> Unit, onSaved: () -> Unit) {
    val scope = rememberCoroutineScope()
    var site by remember { mutableStateOf("") }
    var username by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var hint by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    // The login saved but its details didn't: only the details are left to send.
    var savedAs by remember { mutableStateOf<VaultItem?>(null) }
    val clean = vaultSite(site)

    fun save() {
        val at = clean ?: return
        busy = true; error = null
        scope.launch {
            val item = savedAs ?: run {
                val taken = items.mapNotNull { it.savedName }.toSet()
                val name = if (at !in taken) at else generateSequence(2) { it + 1 }.map { "$at-$it" }.first { it !in taken }
                val e = VaultApi.addLogin(host.backend, name, at, password)
                if (e != null) { busy = false; error = e; return@launch }
                password = ""
                onSaved()
                VaultItem("saved:$name", "login", name, null, at, null, 0, false, emptyList()).also { savedAs = it }
            }
            val u = username.trim().ifEmpty { null }
            val h = hint.trim().ifEmpty { null }
            val e = if (u == null && h == null) null else VaultApi.setDetails(host.backend, item, u, h, null)
            busy = false
            if (e != null) error = "The password is saved, but the other details aren't. $e" else { onSaved(); onDismiss() }
        }
    }

    LibrarySheet(
        title = "New login", testTag = "vaultAddLogin", onDismiss = onDismiss, leading = LibrarySheetAction("Cancel", onClick = onDismiss),
        trailing = LibrarySheetAction(if (busy) "Saving…" else "Save", enabled = !busy && clean != null && (password.isNotEmpty() || savedAs != null), bold = true, testTag = "vaultSaveLogin") { save() },
    ) {
        SheetColumn {
            SField("Website", site, "vaultNewSite", { site = it }, enabled = !busy && savedAs == null)
            SField("Email or username", username, "vaultNewUsername", { username = it }, enabled = !busy)
            if (savedAs == null) {
                SecretField("Password", password, "vaultNewPassword", !busy) { password = it }
                SNote("You can replace it later, but not view it.")
            }
            SField("When should bots use it? (optional)", hint, "vaultNewHint", { hint = it }, enabled = !busy)
            SError(error)
            SNote("Bots ask you before using it. You can change that after it is saved.")
        }
    }
}

@Composable
private fun AddKeySheet(host: SettingsHost, items: List<VaultItem>, onDismiss: () -> Unit, onSaved: () -> Unit) {
    val scope = rememberCoroutineScope()
    var bots by remember { mutableStateOf<List<BotRecord>?>(null) }
    var botsFailed by remember { mutableStateOf(false) }
    var tick by remember { mutableIntStateOf(0) }
    var botId by remember { mutableStateOf<String?>(null) }
    var key by remember { mutableStateOf("") }
    var value by remember { mutableStateOf("") }
    var hint by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var saved by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    // Saving under a name the bot already has would replace that key's value.
    val duplicate = !saved && !busy && items.any { i -> i.isKey && i.savedName == null && i.name == key && i.bots.any { it.id == botId } }
    LaunchedEffect(tick) {
        botsFailed = false
        val r = VaultApi.bots(host.backend)
        if (r == null) botsFailed = true else { bots = r; if (r.size == 1) botId = r[0].id }
    }

    fun save() {
        val bot = botId ?: return
        busy = true; error = null
        scope.launch {
            if (!saved) {
                val e = VaultApi.setBotKey(host.backend, bot, key, value, hint.trim().ifEmpty { null })
                if (e != null) { busy = false; error = e; return@launch }
                value = ""; saved = true
            }
            // A new key starts at Ask on the computer. A name that was already there keeps its old rule, so set Ask here too.
            val item = (VaultApi.items(host.backend) as? VaultLoad.Ready)?.value?.firstOrNull { i -> i.isKey && i.savedName == null && i.name == key && i.bots.any { it.id == bot } }
            val e = if (item == null) "Try again." else VaultApi.setRule(host.backend, item, bot, VaultRule.Ask)
            busy = false
            onSaved()
            if (e != null) error = "The key is saved, but it isn't set to Ask yet. $e" else onDismiss()
        }
    }

    LibrarySheet(
        title = "New key", testTag = "vaultAddKey", onDismiss = onDismiss, leading = LibrarySheetAction("Cancel", onClick = onDismiss),
        trailing = LibrarySheetAction(if (busy) "Saving…" else if (saved) "Set to Ask" else "Save", enabled = !busy && !duplicate && botId != null && key.isNotEmpty() && (value.isNotEmpty() || saved), bold = true, testTag = "vaultSaveKey") { save() },
    ) {
        SheetColumn {
            SField("Name, like OPENAI_API_KEY", key, "vaultNewKey", { t -> key = t.uppercase().replace(Regex("[^A-Z0-9_]"), "_").take(64) }, enabled = !busy && !saved)
            if (!saved) {
                SecretField("Value", value, "vaultNewValue", !busy) { value = it }
                SNote("You can replace it later, but not view it.")
            }
            SField("When should bots use it? (optional)", hint, "vaultNewKeyHint", { hint = it }, enabled = !busy && !saved)
            SLabel("Bot")
            val list = bots
            when {
                botsFailed -> { SError("Couldn't load your bots."); SButton("Try again", "vaultBotsRetry") { tick++ } }
                list == null -> SNote("Loading your bots…")
                list.isEmpty() -> SNote("A key belongs to one bot. Make a bot first, then add the key.")
                else -> SCard {
                    list.forEachIndexed { i, b ->
                        if (i > 0) SDivider()
                        SRow(b.displayName, "vaultKeyBot_${b.id}", value = if (b.id == botId) "Selected" else null, chevron = false, enabled = !busy && !saved, onClick = { botId = b.id })
                    }
                }
            }
            if (duplicate) SError("This bot already has a key with that name. Open it in the list to replace it.")
            SError(error)
            SNote("The bot asks you before it is given the key.")
        }
    }
}
