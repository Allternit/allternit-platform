package com.allternit.feature.computer

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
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
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitStatic
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR
import com.allternit.feature.artifacts.bool
import com.allternit.feature.artifacts.listUnder
import com.allternit.feature.artifacts.num
import com.allternit.feature.artifacts.obj
import com.allternit.feature.artifacts.str
import com.allternit.feature.chat.ChatBackend
import com.allternit.feature.chat.RuntimeCall
import kotlinx.coroutines.launch
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/*
 * Computers: Quick connect + Add a computer (Shell IA 12-04, step A6; DECISIONS "ACI = More", O3, O5; web W7
 * src/components/computers/add/{QuickConnectField,AddComputerSheet}.tsx). One field splits live into User / Host /
 * Port chips plus the vault Key. Save & connect saves the host on the user's computer (runtime POST
 * /api/v1/ssh-connections, which also lists it as a `computers` row) and connects (POST /:id/connect), showing every
 * real answer: connected, auth_failed (one-time password + Copy public key), unreachable, host_key_changed and request
 * errors. Found on your network and Import ~/.ssh/config read that computer only; a 404 disables their tile with the
 * reason. Every call rides the relay to the picked computer (ChatBackend.runtimeJson), the same allternit-api that
 * Desktop's add sheet talks to.
 */

// ---- Runtime calls ----

internal const val LOCAL_RUNTIME_ONLY_COPY = "Only the Allternit app on your own computer can read its SSH config or scan its network."
internal const val OLDER_RUNTIME_COPY = "The Allternit app on your computer does not have this yet. Update it, then open this again."
internal const val NO_COMPUTER_COPY = "Connect a computer first. Allternit Desktop on your computer saves and dials SSH hosts."

/** One local-runtime read: the value, or why not (W7 LocalRuntimeResult). */
internal sealed interface RuntimeRead<out T> {
    data class Ok<T>(val value: T) : RuntimeRead<T>
    /** [localOnly]: a 404 (the gate, or an older runtime without the route); the tile is disabled, no retry. */
    data class Off(val message: String, val localOnly: Boolean = false) : RuntimeRead<Nothing>
}

/** A non-2xx runtime answer in words (W7 localRuntimeFailure). Pure; exported for tests. */
internal fun runtimeFailure(status: Int, code: String?, message: String?): RuntimeRead.Off {
    val words = message?.takeIf { it.isNotBlank() && !Regex("^[a-z0-9_]+$").matches(it) }
    return when (status) {
        404, 405, 501 -> RuntimeRead.Off(if (code == "local_runtime_only") words ?: LOCAL_RUNTIME_ONLY_COPY else OLDER_RUNTIME_COPY, localOnly = true)
        503 -> RuntimeRead.Off(words ?: "Your computer could not do that right now.")
        else -> RuntimeRead.Off(words ?: "Your computer refused that (HTTP $status).")
    }
}

/** The connect answer (W7 SSHConnectResult). [status]: connected, auth_failed, unreachable, host_key_changed or error. */
internal data class SshConnectResult(
    val success: Boolean,
    val status: String,
    /** Set whenever [success] is false: the runtime's message, else a plain fallback. */
    val error: String? = null,
    val message: String? = null,
    val fingerprint: String? = null,
    val expectedFingerprint: String? = null,
    val keyInstalled: Boolean = false,
)

private val CONNECT_FALLBACK = mapOf(
    "auth_failed" to "The server refused the sign-in.",
    "unreachable" to "The host did not answer.",
    "host_key_changed" to "The host key is not the one seen last time, so Allternit did not sign in.",
    "error" to "The server did not connect.",
)

/**
 * A 200 connect answer as a result. A 200 with status auth_failed, unreachable or host_key_changed is NOT success
 * (platform #3700 GAP: the old clients reported success with no text). Pure; exported for tests.
 */
internal fun connectResultOf(o: JsonObject?): SshConnectResult {
    val raw = o.str("status")
    val outcome = if (raw in setOf("connected", "auth_failed", "unreachable", "host_key_changed")) raw!! else "error"
    val success = outcome == "connected" && o.bool("success") != false
    val message = o.str("message")?.takeIf { it.isNotBlank() }
    val status = if (success) "connected" else if (outcome == "connected") "error" else outcome
    return SshConnectResult(
        success = success,
        status = status,
        error = if (success) null else message ?: o.str("error_message") ?: CONNECT_FALLBACK[status],
        message = message,
        fingerprint = o.str("fingerprint"),
        expectedFingerprint = o.str("expected_fingerprint"),
        keyInstalled = o.bool("key_installed") == true,
    )
}

/** The result of Trust new key. */
internal sealed interface SshTrustResult {
    data class Answer(val result: SshConnectResult) : SshTrustResult
    /** 409: the runtime's words (they name the key the server showed and the one given). */
    data class Refused(val message: String) : SshTrustResult
    data class Failed(val message: String) : SshTrustResult
}

internal data class VaultKey(val id: String, val name: String)
internal data class FoundComputer(val name: String, val host: String, val port: Int, val address: String?)
internal data class ConfigHost(val alias: String, val hostname: String, val user: String?, val port: Int)
internal data class ConfigHosts(val found: Boolean, val hosts: List<ConfigHost>)

/** The add sheet's routes on the user's computer (allternit-api, platform #3700 / #3707), through the relay. */
internal class SshAddApi(private val backend: ChatBackend) {
    private suspend fun <T> call(method: String, path: String, body: JsonObject? = null, pick: (JsonElement) -> T): RuntimeRead<T> =
        when (val r = backend.runtimeJson(method, path, body?.toString())) {
            is RuntimeCall.Ok -> RuntimeRead.Ok(pick(r.body))
            RuntimeCall.NoComputer -> RuntimeRead.Off(NO_COMPUTER_COPY, localOnly = true)
            is RuntimeCall.Http -> runtimeFailure(r.status, r.code, r.message)
            is RuntimeCall.Failed -> RuntimeRead.Off(r.message)
        }

    private fun esc(s: String) = com.allternit.feature.artifacts.LibraryNet.escape(s)

    /** POST /api/v1/ssh-connections → the saved connection's id. */
    suspend fun create(name: String, parsed: HostParse.Parsed, keyId: String?): RuntimeRead<String> =
        call("POST", "/api/v1/ssh-connections", buildJsonObject {
            put("name", name)
            put("host", HostParse.hostForApi(parsed.host))
            put("port", parsed.port)
            put("username", parsed.user)
            put("auth_type", if (keyId != null) "key" else "password")
            if (keyId != null) put("key_id", keyId)
        }) { it.obj.str("id").orEmpty() }

    /** POST /api/v1/ssh-connections/:id/connect, with `one_time_password` once after auth_failed (never kept here). */
    suspend fun connect(id: String, oneTimePassword: String? = null): SshConnectResult =
        when (val r = call("POST", "/api/v1/ssh-connections/${esc(id)}/connect", buildJsonObject { if (oneTimePassword != null) put("one_time_password", oneTimePassword) }) { it.obj }) {
            is RuntimeRead.Ok -> connectResultOf(r.value)
            is RuntimeRead.Off -> SshConnectResult(success = false, status = "error", error = r.message)
        }

    /**
     * POST /api/v1/ssh-connections/:id/trust-host-key {fingerprint}: pins the new key only if it is exactly the one the
     * computer saw on the last host_key_changed attempt, then connects (200 = the normal connect answer). 409 = refused.
     */
    suspend fun trustHostKey(id: String, fingerprint: String): SshTrustResult =
        when (val r = backend.runtimeJson("POST", "/api/v1/ssh-connections/${esc(id)}/trust-host-key", buildJsonObject { put("fingerprint", fingerprint) }.toString())) {
            is RuntimeCall.Ok -> SshTrustResult.Answer(connectResultOf(r.body.obj))
            RuntimeCall.NoComputer -> SshTrustResult.Failed(NO_COMPUTER_COPY)
            is RuntimeCall.Http ->
                if (r.status == 409) SshTrustResult.Refused(r.message?.takeIf { it.isNotBlank() } ?: "The key changed again, so Allternit did not trust it. Try again.")
                else SshTrustResult.Failed(runtimeFailure(r.status, r.code, r.message).message)
            is RuntimeCall.Failed -> SshTrustResult.Failed(r.message)
        }

    /** GET /api/v1/ssh-keys: the vault keys on that computer. */
    suspend fun keys(): RuntimeRead<List<VaultKey>> = call("GET", "/api/v1/ssh-keys") { b ->
        b.listUnder("keys", "items").mapNotNull { o -> VaultKey(o.str("id") ?: return@mapNotNull null, o.str("name") ?: "Key") }
    }

    /** POST /api/v1/ssh-keys/generate: a new ed25519 vault key. The private key in the answer is never read. */
    suspend fun createKey(): RuntimeRead<VaultKey?> =
        call("POST", "/api/v1/ssh-keys/generate", buildJsonObject { put("name", "allternit-ed25519"); put("type", "ed25519") }) { b ->
            b.obj?.let { o -> o.str("id")?.let { VaultKey(it, o.str("name") ?: "allternit-ed25519") } }
        }

    /** GET /api/v1/ssh-keys/:id → its public key (Copy public key). */
    suspend fun publicKey(id: String): RuntimeRead<String> = call("GET", "/api/v1/ssh-keys/${esc(id)}") { b ->
        (b.obj.str("public_key") ?: b.obj.str("publicKey")).orEmpty().trim()
    }

    /** GET /api/v1/computers/discover (mDNS on that computer's network, about 2 s). */
    suspend fun discover(): RuntimeRead<List<FoundComputer>> = call("GET", "/api/v1/computers/discover") { b ->
        b.listUnder("computers").mapNotNull { o ->
            val host = o.str("host") ?: return@mapNotNull null
            val address = (o["addresses"] as? JsonArray)?.firstOrNull()?.let { (it as? JsonPrimitive)?.content }
            FoundComputer(o.str("name") ?: host, host, o.num("port")?.toInt() ?: HostParse.DEFAULT_PORT, address)
        }
    }

    /** GET /api/v1/ssh-connections/config-hosts (~/.ssh/config on that computer; never key contents). */
    suspend fun configHosts(): RuntimeRead<ConfigHosts> = call("GET", "/api/v1/ssh-connections/config-hosts") { b ->
        ConfigHosts(b.obj.bool("found") == true, b.listUnder("hosts").mapNotNull { o ->
            ConfigHost(o.str("alias") ?: return@mapNotNull null, o.str("hostname") ?: return@mapNotNull null, o.str("user"), o.num("port")?.toInt() ?: HostParse.DEFAULT_PORT)
        })
    }

    /**
     * The computer's saved SSH hosts as console rows (decision O5): GET /api/v1/computers?kind=byo_vps, provider ssh.
     * No computer, a 404 or any failure = empty and no error: the console shows its cloud list.
     */
    suspend fun savedServers(): List<ConsoleComputer> = when (val r = call("GET", "/api/v1/computers?kind=byo_vps") { it.listUnder("computers") }) {
        is RuntimeRead.Ok -> r.value.mapNotNull(::savedServerRow)
        is RuntimeRead.Off -> emptyList()
    }
}

internal const val SAVED_SERVER_GROUP = "Your servers"
internal const val SAVED_SERVER_LABEL = "Your server"
private val SAVED_SERVER_STATUS = mapOf("running" to "online", "stopped" to "stopped", "error" to "error", "creating" to "starting")

/** A runtime `computers` row (kind byo_vps, provider ssh) as a console row (web savedServerRow); null for any other row. */
internal fun savedServerRow(o: JsonObject): ConsoleComputer? {
    if (o.str("kind") != "byo_vps" || o.str("provider") != "ssh" || o.str("status") == "deleted") return null
    val id = o.str("id") ?: return null
    val native = o.str("native_id")?.takeIf { it.isNotBlank() && it != id }
    val status = o.str("status").orEmpty()
    return ConsoleComputer(
        id = id,
        name = o.str("name")?.takeIf { it.isNotBlank() } ?: o.str("host") ?: SAVED_SERVER_LABEL,
        provider = SAVED_SERVER_LABEL,
        region = o.str("region"),
        os = o.str("os")?.takeIf { it.isNotBlank() } ?: "SSH",
        status = SAVED_SERVER_STATUS[status] ?: status,
        lastSample = null,
        servicesCount = null,
        address = o.str("host"),
        kind = "paired",
        group = SAVED_SERVER_GROUP,
        aliases = listOfNotNull(native),
    )
}

/**
 * Cloud console rows plus the saved SSH servers (web mergeSavedServers). A server is left out when the cloud list already
 * has it (its id or native id is a cloud row's id or alias), and saved rows that share a native id appear once.
 */
internal fun mergeSavedServers(cloud: List<ConsoleComputer>, saved: List<ConsoleComputer>): List<ConsoleComputer> {
    if (saved.isEmpty()) return cloud
    val known = HashSet<String>()
    cloud.forEach { known.add(it.id); known.addAll(it.aliases) }
    val extra = saved.filter { s ->
        val keys = listOf(s.id) + s.aliases
        if (keys.any { it in known }) false else { known.addAll(keys); true }
    }
    return if (extra.isEmpty()) cloud else cloud + extra
}

// ---- Quick connect ----

/** The Quick connect field above the console: typing `user@host[:port]` parses live; Connect opens the add sheet with it. */
@Composable
internal fun AciQuickConnectField(onConnect: (String) -> Unit) {
    val c = AllternitTheme.colors
    var text by remember { mutableStateOf("") }
    val parsed = HostParse.parse(text)
    fun go() {
        if (parsed == null) return
        onConnect(text.trim())
        text = ""
    }
    Row(
        Modifier.padding(bottom = 12.dp).fillMaxWidth().heightIn(min = 52.dp).clip(RoundedCornerShape(12.dp)).background(c.fillNeutral)
            .padding(start = 12.dp, end = 6.dp).testTag("aciQuickConnect"),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(painterResource(DesignR.drawable.ph_terminal_window), null, tint = c.textSecondary, modifier = Modifier.size(18.dp))
        androidx.compose.foundation.text.BasicTextField(
            value = text,
            onValueChange = { text = it },
            singleLine = true,
            textStyle = TextStyle(color = c.textPrimary, fontSize = 15.sp, fontFamily = FontFamily.Monospace),
            cursorBrush = androidx.compose.ui.graphics.SolidColor(c.textPrimary),
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go),
            keyboardActions = KeyboardActions(onGo = { go() }),
            modifier = Modifier.weight(1f).semantics { contentDescription = "Quick connect" }.testTag("aciQuickConnectField"),
            decorationBox = { inner ->
                Box(contentAlignment = Alignment.CenterStart) {
                    if (text.isEmpty()) Text("Quick connect: user@host", color = c.textTertiary, fontSize = 15.sp, fontFamily = FontFamily.Monospace, maxLines = 1)
                    inner()
                }
            },
        )
        if (parsed != null) {
            Box(
                Modifier.heightIn(min = 40.dp).clip(CircleShape).background(c.textPrimary).clickable(role = Role.Button, onClickLabel = "Connect to ${parsed.host}") { go() }
                    .padding(horizontal = 14.dp).testTag("aciQuickConnectGo"),
                contentAlignment = Alignment.Center,
            ) { Text("Connect", color = c.bgPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold) }
        }
    }
}

// ---- Add a computer ----

private enum class AddPhase { Idle, Saving, Connecting, Done }

private data class SavedHost(val id: String, val target: String, val keyId: String?)

/**
 * "Add a computer": the one field + chips, Save & connect with every real state, Found on your network, and the one-tap
 * tiles (Import ~/.ssh/config, Pair, Cloud). [onSaved] re-reads the console list after a host is saved.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun AciAddComputerSheet(backend: ChatBackend, initial: String, onDismiss: () -> Unit, onSaved: () -> Unit, onPair: () -> Unit) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val api = remember(backend) { SshAddApi(backend) }
    var text by remember { mutableStateOf(initial) }
    /** Name from ~/.ssh/config (its Host alias) while the field still holds that host. */
    var named by remember { mutableStateOf<Pair<String, String>?>(null) }
    val parsed = HostParse.parse(text)

    var keys by remember { mutableStateOf<RuntimeRead<List<VaultKey>>?>(null) }
    var keyId by remember { mutableStateOf<String?>(null) }
    var keyMenu by remember { mutableStateOf(false) }
    var keyBusy by remember { mutableStateOf(false) }
    var keyError by remember { mutableStateOf<String?>(null) }
    var found by remember { mutableStateOf<RuntimeRead<List<FoundComputer>>?>(null) }
    var scanNonce by remember { mutableIntStateOf(0) }
    var config by remember { mutableStateOf<RuntimeRead<ConfigHosts>?>(null) }
    var configNonce by remember { mutableIntStateOf(0) }
    var importOpen by remember { mutableStateOf(false) }

    var phase by remember { mutableStateOf(AddPhase.Idle) }
    var saved by remember { mutableStateOf<SavedHost?>(null) }
    var result by remember { mutableStateOf<SshConnectResult?>(null) }
    var requestError by remember { mutableStateOf<String?>(null) }
    var otp by remember { mutableStateOf("") }
    var copy by remember { mutableStateOf<Pair<Boolean, String>?>(null) }
    // Trust new key: the confirm step is open / its request is running / the 409 words it got.
    var trustConfirm by remember { mutableStateOf(false) }
    var trustBusy by remember { mutableStateOf(false) }
    var trustRefused by remember { mutableStateOf<String?>(null) }

    // Scan and read only while the sheet is open (S0 §8: no background scanning).
    LaunchedEffect(scanNonce) { found = null; found = api.discover() }
    LaunchedEffect(configNonce) { config = null; config = api.configHosts() }
    LaunchedEffect(Unit) {
        val r = api.keys()
        keys = r
        if (r is RuntimeRead.Ok) keyId = r.value.firstOrNull()?.id
    }

    val target = parsed?.let { "${it.user}@${it.host}:${it.port}" }.orEmpty()
    val busy = phase == AddPhase.Saving || phase == AddPhase.Connecting
    // A new target or key means a new saved host; the old answer no longer applies.
    val current = saved?.takeIf { it.target == target && it.keyId == keyId }
    val shown = if (current != null) result else null

    fun edit(value: String) {
        text = value
        requestError = null
        copy = null
        if (named != null && named?.first != value) named = null
    }

    suspend fun connect(id: String, password: String? = null) {
        trustConfirm = false
        trustRefused = null
        phase = AddPhase.Connecting
        requestError = null
        result = api.connect(id, password)
        phase = AddPhase.Done
        onSaved()
    }

    fun saveAndConnect() {
        val p = parsed ?: return
        if (busy) return
        val existing = current
        scope.launch {
            if (existing != null) { connect(existing.id); return@launch }
            phase = AddPhase.Saving
            requestError = null; result = null; copy = null
            val name = named?.takeIf { it.first == text }?.second ?: p.host
            when (val r = api.create(name, p, keyId)) {
                is RuntimeRead.Ok -> if (r.value.isEmpty()) {
                    phase = AddPhase.Idle
                    requestError = "Your computer saved nothing for this host. Try again."
                } else {
                    saved = SavedHost(r.value, target, keyId)
                    connect(r.value)
                }
                is RuntimeRead.Off -> { phase = AddPhase.Idle; requestError = r.message }
            }
        }
    }

    /** Pin the key the server showed, then continue the connect flow with its answer. */
    fun trustNewKey(fingerprint: String) {
        val host = current ?: return
        if (busy || trustBusy) return
        trustBusy = true
        scope.launch {
            when (val t = api.trustHostKey(host.id, fingerprint)) {
                is SshTrustResult.Answer -> { trustRefused = null; trustConfirm = false; result = t.result; phase = AddPhase.Done; onSaved() }
                is SshTrustResult.Refused -> { trustConfirm = false; trustRefused = t.message }
                is SshTrustResult.Failed -> { trustConfirm = false; trustRefused = t.message }
            }
            trustBusy = false
        }
    }

    fun signInOnce() {
        val host = current ?: return
        if (otp.isEmpty() || busy) return
        val pw = otp
        otp = "" // never kept after it is sent
        scope.launch { connect(host.id, pw) }
    }

    fun copyPublicKey() {
        val id = current?.keyId ?: keyId ?: return
        scope.launch {
            copy = when (val r = api.publicKey(id)) {
                is RuntimeRead.Off -> false to r.message
                is RuntimeRead.Ok -> if (r.value.isEmpty()) false to "This key has no public part." else {
                    runCatching {
                        (context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager).setPrimaryClip(ClipData.newPlainText("Public key", r.value))
                    }.fold(
                        { true to "Public key copied. Add it to ~/.ssh/authorized_keys on the host, then Try again." },
                        { false to r.value },
                    )
                }
            }
        }
    }

    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true), containerColor = c.bgPrimary) {
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(start = 20.dp, end = 20.dp, bottom = 28.dp).testTag("aciAddComputerSheet"),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text("Add a computer", color = c.textPrimary, fontSize = 22.sp, fontWeight = FontWeight.SemiBold)
            OutlinedTextField(
                value = text,
                onValueChange = { edit(it) },
                enabled = !busy,
                singleLine = true,
                placeholder = { Text("user@host, IP, or a name", fontFamily = FontFamily.Monospace) },
                leadingIcon = { Icon(painterResource(DesignR.drawable.ph_terminal_window), null, tint = c.textSecondary, modifier = Modifier.size(18.dp)) },
                textStyle = TextStyle(fontFamily = FontFamily.Monospace, fontSize = 15.sp),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go),
                keyboardActions = KeyboardActions(onGo = { saveAndConnect() }),
                modifier = Modifier.fillMaxWidth().semantics { contentDescription = "Computer address" }.testTag("aciAddField"),
            )
            if (text.isNotBlank() && parsed == null) Text("Type a host, like deploy@box.example.com:2200.", color = c.textTertiary, fontSize = 13.sp)
            if (parsed != null) {
                FlowChips {
                    AddChip("User", parsed.user)
                    AddChip("Host", parsed.host)
                    AddChip("Port", parsed.port.toString())
                    // Key chip: a picker over the vault keys, Create a vault key when there are none, or password only.
                    val list = (keys as? RuntimeRead.Ok)?.value.orEmpty()
                    when {
                        keys == null -> AddChip("Key", "…", mono = false)
                        list.isNotEmpty() -> Box {
                            AddChip("Key", (list.firstOrNull { it.id == keyId }?.name ?: list.first().name) + " · vault", mono = false,
                                onClick = if (busy) null else ({ keyMenu = true }), tag = "aciAddChipKey")
                            androidx.compose.material3.DropdownMenu(expanded = keyMenu, onDismissRequest = { keyMenu = false }) {
                                list.forEach { k ->
                                    androidx.compose.material3.DropdownMenuItem(text = { Text("${k.name} · vault") }, onClick = { keyId = k.id; keyMenu = false })
                                }
                            }
                        }
                        keys is RuntimeRead.Ok -> AddChip("Key", if (keyBusy) "Creating key…" else "Create a vault key", mono = false, tag = "aciAddChipKey",
                            onClick = if (keyBusy) null else ({
                                keyBusy = true; keyError = null
                                scope.launch {
                                    when (val r = api.createKey()) {
                                        is RuntimeRead.Ok -> r.value?.let { k -> keys = RuntimeRead.Ok(listOf(k) + list); keyId = k.id }
                                            ?: run { keyError = "Your computer made no key. Try again." }
                                        is RuntimeRead.Off -> keyError = r.message
                                    }
                                    keyBusy = false
                                }
                            }))
                        else -> AddChip("Key", "none, password only", mono = false)
                    }
                }
                keyError?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 13.sp) }
                Box(
                    Modifier.fillMaxWidth().heightIn(min = 52.dp).alpha(if (busy) 0.5f else 1f).clip(CircleShape).background(c.textPrimary)
                        .clickable(enabled = !busy, role = Role.Button) { saveAndConnect() }.testTag("aciAddSaveConnect"),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        when {
                            phase == AddPhase.Saving -> "Saving…"
                            phase == AddPhase.Connecting -> "Connecting…"
                            shown?.success == true -> "Connect again"
                            else -> "Save & connect"
                        },
                        color = c.bgPrimary, fontSize = 16.sp, fontWeight = FontWeight.SemiBold,
                    )
                }
            }

            // The answer: an error, busy, or the connect result.
            val err = requestError
            when {
                err != null -> StateCard("aciAddStateError") { Warn(err, AllternitStatic.StatusError) }
                busy -> StateCard("aciAddStateBusy") {
                    Text(
                        if (phase == AddPhase.Saving) "Saving ${parsed?.user}@${parsed?.host}…" else "Connecting to ${parsed?.host}… this can take up to 8 seconds.",
                        color = c.textSecondary, fontSize = 14.sp,
                    )
                }
                shown != null -> ResultCard(
                    shown, parsed?.host.orEmpty(), hasKey = current?.keyId != null, otp = otp, onOtp = { otp = it }, copy = copy,
                    onSignInOnce = { signInOnce() }, onCopyKey = { copyPublicKey() }, onRetry = { saveAndConnect() },
                    trustConfirm = trustConfirm, trustBusy = trustBusy, trustRefused = trustRefused,
                    onTrustOpen = { trustRefused = null; trustConfirm = true }, onTrustCancel = { trustConfirm = false },
                    onTrust = { fp -> trustNewKey(fp) },
                )
            }
            if (shown?.success == true) Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.CenterEnd) { AciPillButton("Done", "aciAddDone") { onDismiss() } }

            SheetLabel("Found on your network")
            when (val f = found) {
                null -> Text("Looking on your network…", color = c.textTertiary, fontSize = 13.sp, modifier = Modifier.testTag("aciAddFoundScanning"))
                is RuntimeRead.Off -> Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(f.message, color = c.textTertiary, fontSize = 13.sp, modifier = Modifier.testTag("aciAddFoundOff"))
                    if (!f.localOnly) AciPillButton("Scan again", "aciAddScanAgain") { scanNonce++ }
                }
                is RuntimeRead.Ok -> if (f.value.isEmpty()) Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("Nothing found. Computers with Remote Login (SSH) turned on show up here.", color = c.textTertiary, fontSize = 13.sp, modifier = Modifier.testTag("aciAddFoundEmpty"))
                    AciPillButton("Scan again", "aciAddScanAgain") { scanNonce++ }
                } else Column(Modifier.fillMaxWidth()) {
                    f.value.forEach { comp ->
                        PickRow(
                            DesignR.drawable.ph_desktop, comp.name,
                            listOfNotNull(comp.host, comp.address, if (comp.port != HostParse.DEFAULT_PORT) "port ${comp.port}" else null).joinToString(" · "),
                            "aciAddFoundRow", enabled = !busy,
                        ) { edit(HostParse.format(null, comp.host, comp.port)) }
                    }
                }
            }

            SheetLabel("One tap")
            Row(Modifier.fillMaxWidth().height(androidx.compose.foundation.layout.IntrinsicSize.Min), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                val tile = Modifier.weight(1f).fillMaxHeight()
                when (val cf = config) {
                    null -> Tile(DesignR.drawable.ph_file_text, "Import", "Reading ~/.ssh/config…", "aciAddTileImport", tile, enabled = false)
                    is RuntimeRead.Off -> Tile(DesignR.drawable.ph_file_text, "Import", cf.message, "aciAddTileImport", tile,
                        enabled = !cf.localOnly, onClick = if (cf.localOnly) null else ({ configNonce++ }))
                    is RuntimeRead.Ok -> if (!cf.value.found || cf.value.hosts.isEmpty()) {
                        Tile(DesignR.drawable.ph_file_text, "Import", if (cf.value.found) "No hosts in ~/.ssh/config." else "No ~/.ssh/config on your computer.", "aciAddTileImport", tile, enabled = false)
                    } else {
                        val n = cf.value.hosts.size
                        Tile(DesignR.drawable.ph_file_text, "Import", "~/.ssh/config · $n ${if (n == 1) "host" else "hosts"}", "aciAddTileImport", tile) { importOpen = !importOpen }
                    }
                }
                Tile(DesignR.drawable.ph_link_simple, "Pair", "a Mac or PC with a code", "aciAddTilePair", tile) { onPair() }
                // Android has no hosted-computer flow yet (web opens "Get a hosted computer"): the tile says where to get one.
                Tile(DesignR.drawable.ph_cloud, "Cloud", "Get one in Allternit Desktop or on ai.allternit.com", "aciAddTileCloud", tile, enabled = false)
            }
            val cf = config
            if (importOpen && cf is RuntimeRead.Ok) {
                Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).border(1.dp, c.borderSubtle, RoundedCornerShape(12.dp)).testTag("aciAddImportList")) {
                    cf.value.hosts.forEach { h ->
                        val value = HostParse.format(h.user, h.hostname, h.port)
                        PickRow(null, h.alias, value, "aciAddImportRow", enabled = !busy, padStart = 12.dp) {
                            edit(value); named = value to h.alias; importOpen = false
                        }
                    }
                }
            }
        }
    }
}

@OptIn(androidx.compose.foundation.layout.ExperimentalLayoutApi::class)
@Composable
private fun FlowChips(content: @Composable () -> Unit) {
    androidx.compose.foundation.layout.FlowRow(
        Modifier.fillMaxWidth().testTag("aciAddChips"),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) { content() }
}

@Composable
private fun AddChip(k: String, v: String, mono: Boolean = true, onClick: (() -> Unit)? = null, tag: String = "aciAddChip$k") {
    val c = AllternitTheme.colors
    Row(
        Modifier.heightIn(min = 32.dp).clip(RoundedCornerShape(8.dp)).background(c.fillNeutral)
            .then(if (onClick != null) Modifier.clickable(role = Role.Button, onClick = onClick) else Modifier)
            .padding(horizontal = 9.dp, vertical = 5.dp).testTag(tag),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        if (k == "Key") Icon(painterResource(DesignR.drawable.ph_key), null, tint = c.textTertiary, modifier = Modifier.size(12.dp))
        Text(k, color = c.textTertiary, fontSize = 13.sp)
        Text(v, color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.Medium, fontFamily = if (mono) FontFamily.Monospace else FontFamily.Default,
            maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
private fun SheetLabel(text: String) {
    Text(text.uppercase(), color = AllternitTheme.colors.textTertiary, fontSize = 11.sp, letterSpacing = 0.8.sp, fontFamily = FontFamily.Monospace,
        modifier = Modifier.padding(top = 8.dp))
}

@Composable
private fun StateCard(tag: String, content: @Composable () -> Unit) {
    Column(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).background(AllternitTheme.colors.fillNeutral).padding(12.dp)
            .semantics { liveRegion = LiveRegionMode.Polite }.testTag(tag),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) { content() }
}

@Composable
private fun Warn(text: String, tint: androidx.compose.ui.graphics.Color) {
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Icon(painterResource(DesignR.drawable.ph_warning_fill), null, tint = tint, modifier = Modifier.padding(top = 2.dp).size(15.dp))
        Text(text, color = AllternitTheme.colors.textPrimary, fontSize = 14.sp)
    }
}

@Composable
private fun Mono(text: String, secondary: Boolean = false) {
    val c = AllternitTheme.colors
    SelectionContainer { Text(text, color = if (secondary) c.textSecondary else c.textTertiary, fontSize = 12.sp, fontFamily = FontFamily.Monospace) }
}

/** The connect answer: connected, auth_failed (one-time password + Copy public key), host_key_changed, unreachable / error. */
@Composable
private fun ResultCard(
    r: SshConnectResult, host: String, hasKey: Boolean, otp: String, onOtp: (String) -> Unit, copy: Pair<Boolean, String>?,
    onSignInOnce: () -> Unit, onCopyKey: () -> Unit, onRetry: () -> Unit,
    trustConfirm: Boolean = false, trustBusy: Boolean = false, trustRefused: String? = null,
    onTrustOpen: () -> Unit = {}, onTrustCancel: () -> Unit = {}, onTrust: (String) -> Unit = {},
) {
    val c = AllternitTheme.colors
    when {
        r.success -> StateCard("aciAddStateConnected") {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Icon(painterResource(DesignR.drawable.ph_check_circle_fill), null, tint = AllternitStatic.StatusSuccess, modifier = Modifier.size(16.dp))
                Text("Connected to $host", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
            }
            r.message?.let { Text(it, color = c.textSecondary, fontSize = 14.sp) }
            if (r.keyInstalled && r.message == null) Text("Your public key was added to ~/.ssh/authorized_keys on the host.", color = c.textSecondary, fontSize = 14.sp)
            r.fingerprint?.let { Mono("Host key $it") }
            Text("It is listed in Computers as “Your server”.", color = c.textTertiary, fontSize = 13.sp)
        }
        r.status == "auth_failed" || (r.status == "error" && !hasKey) -> StateCard("aciAddStateAuthFailed") {
            Warn(r.error.orEmpty(), AllternitStatic.StatusWarning)
            r.fingerprint?.let { Mono("Host key $it") }
            Text(
                "Sign in once with the host’s password. " +
                    (if (hasKey) "Allternit adds your vault key to the host, so next time the key signs in." else "Pick a vault key first if you want the key added for next time.") +
                    " The password is not saved.",
                color = c.textSecondary, fontSize = 13.sp,
            )
            OutlinedTextField(
                value = otp, onValueChange = onOtp, singleLine = true,
                placeholder = { Text("Password for this sign-in only") },
                visualTransformation = PasswordVisualTransformation(),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, imeAction = ImeAction.Go),
                keyboardActions = KeyboardActions(onGo = { onSignInOnce() }),
                modifier = Modifier.fillMaxWidth().testTag("aciAddOtp"),
            )
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Box(Modifier.alpha(if (otp.isEmpty()) 0.45f else 1f)) { AciPillButton("Sign in once", "aciAddSignInOnce") { onSignInOnce() } }
                if (hasKey) AciPillButton("Copy public key", "aciAddCopyKey") { onCopyKey() }
            }
            copy?.let { (ok, words) ->
                if (ok) Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    Icon(painterResource(DesignR.drawable.ph_check), null, tint = c.textSecondary, modifier = Modifier.size(13.dp))
                    Text(words, color = c.textSecondary, fontSize = 13.sp)
                } else Mono(words, secondary = true)
            }
            AciPillButton("Try again", "aciAddRetry") { onRetry() }
        }
        r.status == "host_key_changed" -> StateCard("aciAddStateHostKeyChanged") {
            Warn(r.error.orEmpty(), AllternitStatic.StatusError)
            r.fingerprint?.let { Mono("Seen now $it", secondary = true) }
            r.expectedFingerprint?.let { Mono("Trusted $it") }
            trustRefused?.let { Warn(it, AllternitStatic.StatusError) }
            val seen = r.fingerprint
            if (trustConfirm && seen != null) {
                Column(Modifier.testTag("aciAddTrustConfirmCard"), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text("Trust the new key for $host?", color = c.textPrimary, fontSize = 15.sp, fontWeight = FontWeight.SemiBold)
                    Mono("New $seen", secondary = true)
                    r.expectedFingerprint?.let { Mono("Trusted until now $it") }
                    Text("Only trust it if you changed this server’s key.", color = c.textSecondary, fontSize = 13.sp)
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Box(Modifier.alpha(if (trustBusy) 0.45f else 1f)) {
                            AciPillButton(if (trustBusy) "Trusting…" else "Trust new key", "aciAddTrustConfirm") { if (!trustBusy) onTrust(seen) }
                        }
                        AciPillButton("Cancel", "aciAddTrustCancel") { if (!trustBusy) onTrustCancel() }
                    }
                }
            } else {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (seen != null) AciPillButton("Trust new key", "aciAddTrustNewKey") { onTrustOpen() }
                    AciPillButton("Try again", "aciAddRetry") { onRetry() }
                }
            }
        }
        else -> StateCard(if (r.status == "unreachable") "aciAddStateUnreachable" else "aciAddStateError") {
            Warn(r.error.orEmpty(), if (r.status == "unreachable") AllternitStatic.StatusWarning else AllternitStatic.StatusError)
            r.fingerprint?.let { Mono("Host key $it") }
            AciPillButton("Try again", "aciAddRetry") { onRetry() }
        }
    }
}

@Composable
private fun PickRow(icon: Int?, title: String, sub: String, tag: String, enabled: Boolean, padStart: androidx.compose.ui.unit.Dp = 2.dp, onClick: () -> Unit) {
    val c = AllternitTheme.colors
    Row(
        Modifier.fillMaxWidth().heightIn(min = 52.dp).clickable(enabled = enabled, role = Role.Button, onClickLabel = "Use $title", onClick = onClick)
            .padding(start = padStart, end = 8.dp, top = 6.dp, bottom = 6.dp).testTag(tag),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        if (icon != null) Icon(painterResource(icon), null, tint = c.textSecondary, modifier = Modifier.size(18.dp))
        Column(Modifier.weight(1f)) {
            Text(title, color = c.textPrimary, fontSize = 15.sp, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(sub, color = c.textTertiary, fontSize = 12.sp, fontFamily = FontFamily.Monospace, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Icon(painterResource(DesignR.drawable.ph_plus), null, tint = c.textSecondary, modifier = Modifier.size(16.dp))
    }
}

@Composable
private fun Tile(icon: Int, title: String, sub: String, tag: String, modifier: Modifier, enabled: Boolean = true, onClick: (() -> Unit)? = null) {
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(12.dp)
    Column(
        modifier.clip(shape).border(1.dp, c.borderSubtle, shape)
            .then(if (enabled && onClick != null) Modifier.clickable(role = Role.Button, onClick = onClick) else Modifier)
            .alpha(if (enabled) 1f else 0.7f)
            .padding(10.dp).testTag(tag),
        verticalArrangement = Arrangement.spacedBy(3.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
            Icon(painterResource(icon), null, tint = c.textPrimary, modifier = Modifier.size(14.dp))
            Text(title, color = c.textPrimary, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
        }
        Text(sub, color = c.textTertiary, fontSize = 11.5.sp, lineHeight = 15.sp)
        Spacer(Modifier.weight(1f))
    }
}

// ---- Pair a computer (Control D1: code, OS steps, download, requirements, waiting) ----

private enum class PairOs(val label: String) { Mac("macOS"), Windows("Windows"), Linux("Linux") }

/** What each step says, and the command it lets you copy (desktop.jsx AddComputerSheet, adapted to the routes that exist). */
private fun pairSteps(os: PairOs): List<Pair<String, String?>> = when (os) {
    PairOs.Mac -> listOf(
        "Install Allternit Desktop for macOS." to null,
        "Open it and sign in with the account you use on this phone. It shows up below on its own." to null,
        "Allow Screen Recording and Accessibility when macOS asks, so you can see and use its screen." to null,
    )
    PairOs.Windows -> listOf(
        "Install Allternit Desktop for Windows." to null,
        "Open it and sign in with the account you use on this phone. It shows up below on its own." to null,
        "Allow the Windows prompt for input control, so you can use its mouse and keyboard." to null,
    )
    PairOs.Linux -> listOf(
        "Run the installer:" to "curl -fsSL https://install.allternit.com | bash",
        "Pair it. It prints a code:" to "gizzi pair",
        "Type that code below and tap Approve." to null,
    )
}

/** The pairing waits this long for the new computer before it says how to check. */
private const val PAIR_WAIT_MS = 10 * 60_000L

/**
 * "Add a computer" for a Mac, PC or Linux box (the Pair tile and the signed-out pill): OS steps with Copy, the download
 * link and requirements, a pairing code you approve here (the code `gizzi pair` prints: `POST {cloud}/api/v1/runtime-pairings/
 * code/:code/approve`, as Settings › Devices does), and a waiting state that watches `runtime-devices` until a new computer
 * appears. Signed out it shows the steps only.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun AciPairSetupSheet(signedIn: Boolean, onDismiss: () -> Unit, onPaired: () -> Unit = {}) {
    val c = AllternitTheme.colors
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var os by remember { mutableStateOf(PairOs.Mac) }
    var code by remember { mutableStateOf("") }
    var approving by remember { mutableStateOf(false) }
    var codeError by remember { mutableStateOf<String?>(null) }
    var copied by remember { mutableStateOf<String?>(null) }
    /** Device ids before the sheet opened; null until read. A new id is the computer that just paired. */
    var known by remember { mutableStateOf<Set<String>?>(null) }
    var paired by remember { mutableStateOf<String?>(null) }
    var timedOut by remember { mutableStateOf(false) }
    LaunchedEffect(signedIn) {
        if (!signedIn) return@LaunchedEffect
        val start = System.currentTimeMillis()
        while (paired == null) {
            val now = (AciApi.devices() as? AciApi.Result.Ok)?.value
            if (now != null) {
                val before = known
                if (before == null) known = now.map { it.id }.toSet()
                else now.firstOrNull { it.id !in before }?.let { paired = it.displayName; onPaired() }
            }
            if (System.currentTimeMillis() - start > PAIR_WAIT_MS) { timedOut = true; break }
            kotlinx.coroutines.delay(4_000)
        }
    }
    val normalized = code.trim().uppercase().replace(" ", "")
    fun copy(text: String) {
        runCatching { (context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager).setPrimaryClip(ClipData.newPlainText("Command", text)) }
            .onSuccess { copied = text }
    }
    fun approve() {
        if (normalized.length < 4 || approving) return
        approving = true
        codeError = null
        scope.launch {
            val r = com.allternit.feature.artifacts.LibraryNet.cloud("POST", "runtime-pairings/code/${com.allternit.feature.artifacts.LibraryNet.escape(normalized)}/approve")
            approving = false
            when {
                r is com.allternit.core.api.ApiResult.Ok -> code = ""
                r is com.allternit.core.api.ApiResult.HttpError && (r.status == 404 || r.status == 410) -> codeError = "This code is wrong or expired. Run gizzi pair again for a new one."
                r is com.allternit.core.api.ApiResult.HttpError && r.status == 401 -> codeError = "Sign in to Allternit to approve a computer."
                r is com.allternit.core.api.ApiResult.Network -> codeError = "You're offline. Nothing was approved."
                else -> codeError = "Couldn't approve this code. Try again."
            }
        }
    }

    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true), containerColor = c.bgPrimary) {
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(start = 20.dp, end = 20.dp, bottom = 28.dp).testTag("aciPairSheet"),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text("Add a computer", color = c.textPrimary, fontSize = 22.sp, fontWeight = FontWeight.SemiBold)
            Text("Connect a Mac, PC or Linux computer to see and use its screen from your phone.", color = c.textSecondary, fontSize = 15.sp)

            // The OS picker: one segmented control, the steps below follow it.
            Row(Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(c.fillNeutral).padding(3.dp).testTag("aciPairOs")) {
                PairOs.entries.forEach { o ->
                    val on = o == os
                    Box(
                        Modifier.weight(1f).heightIn(min = 36.dp).clip(RoundedCornerShape(8.dp)).background(if (on) c.bgPrimary else c.fillNeutral)
                            .clickable(role = Role.Tab, onClickLabel = o.label) { os = o; copied = null }.testTag("aciPairOs${o.name}"),
                        contentAlignment = Alignment.Center,
                    ) { Text(o.label, color = if (on) c.textPrimary else c.textSecondary, fontSize = 13.sp, fontWeight = FontWeight.Medium) }
                }
            }

            pairSteps(os).forEachIndexed { i, (text, command) ->
                Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    Box(Modifier.size(22.dp).clip(CircleShape).background(c.fillNeutral), contentAlignment = Alignment.Center) {
                        Text("${i + 1}", color = c.textPrimary, fontSize = 12.sp, fontWeight = FontWeight.SemiBold)
                    }
                    Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        Text(text, color = c.textPrimary, fontSize = 14.sp)
                        if (command != null) Row(
                            Modifier.fillMaxWidth().clip(RoundedCornerShape(10.dp)).background(c.fillNeutral).padding(start = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            SelectionContainer(Modifier.weight(1f)) {
                                Text(command, color = c.textPrimary, fontSize = 12.5.sp, fontFamily = FontFamily.Monospace, maxLines = 2, overflow = TextOverflow.Ellipsis)
                            }
                            Text(if (copied == command) "Copied" else "Copy", color = c.textPrimary, fontSize = 13.sp, fontWeight = FontWeight.SemiBold,
                                modifier = Modifier.heightIn(min = 40.dp).clickable(role = Role.Button, onClickLabel = "Copy $command") { copy(command) }
                                    .padding(horizontal = 12.dp, vertical = 11.dp).testTag("aciPairCopy"))
                        }
                    }
                }
            }

            Text(
                "Not installed? Download Allternit Desktop at allternit.com/download",
                color = c.textSecondary, fontSize = 13.sp,
                modifier = Modifier.clickable(role = Role.Button, onClickLabel = "Download Allternit Desktop") {
                    com.allternit.feature.artifacts.openUrlExternally(context, "https://allternit.com/download")
                }.padding(vertical = 4.dp).testTag("aciPairDownload"),
            )
            Text(
                "Needs a Mac, Windows PC or Linux computer that is on, online and signed in to this account. It stays reachable while Allternit Desktop (or gizzi on Linux) runs.",
                color = c.textTertiary, fontSize = 12.5.sp, modifier = Modifier.testTag("aciPairRequirements"),
            )

            if (signedIn) {
                SheetLabel("Pairing code")
                Text("Have a code from the computer? Type it here.", color = c.textSecondary, fontSize = 13.sp)
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedTextField(
                        value = code, onValueChange = { code = it; codeError = null }, singleLine = true,
                        placeholder = { Text("XXXX-XXXX", fontFamily = FontFamily.Monospace) },
                        textStyle = TextStyle(fontFamily = FontFamily.Monospace, letterSpacing = 1.5.sp),
                        keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Ascii, imeAction = ImeAction.Go),
                        keyboardActions = KeyboardActions(onGo = { approve() }),
                        modifier = Modifier.weight(1f).testTag("aciPairCode"),
                    )
                    Box(Modifier.alpha(if (normalized.length < 4 || approving) 0.45f else 1f)) {
                        AciPillButton(if (approving) "Approving…" else "Approve", "aciPairApprove") { approve() }
                    }
                }
                codeError?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 13.sp, modifier = Modifier.testTag("aciPairCodeError")) }

                // The waiting state: a pulse-free dot and one line, then the computer's name once it shows up.
                Row(
                    Modifier.padding(top = 4.dp).fillMaxWidth().semantics { liveRegion = LiveRegionMode.Polite }.testTag("aciPairWaiting"),
                    verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    val name = paired
                    Box(Modifier.size(8.dp).clip(CircleShape).background(when {
                        name != null -> AllternitStatic.StatusSuccess
                        timedOut -> c.textTertiary
                        else -> AllternitStatic.StatusWarning
                    }))
                    Text(
                        when {
                            name != null -> "$name is paired. It's in your computers now."
                            timedOut -> "Still nothing. Check the computer is signed in to this account, then pull to refresh."
                            else -> "Waiting for the computer…"
                        },
                        color = c.textSecondary, fontSize = 13.5.sp, modifier = Modifier.weight(1f),
                    )
                    AciPillButton(if (name != null) "Done" else "Cancel", "aciPairDone") { onDismiss() }
                }
            } else {
                Text("Sign in on this phone to approve a code and see the computer appear here.", color = c.textTertiary, fontSize = 13.sp)
            }
        }
    }
}
