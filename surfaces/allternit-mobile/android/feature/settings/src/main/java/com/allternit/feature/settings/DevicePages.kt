package com.allternit.feature.settings

import android.Manifest
import android.content.pm.PackageManager
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import com.allternit.core.api.ApiResult
import com.allternit.core.design.AllternitTheme
import com.allternit.feature.artifacts.LibraryNet
import com.allternit.feature.artifacts.bool
import com.allternit.feature.artifacts.friendly
import com.allternit.feature.artifacts.listUnder
import com.allternit.feature.artifacts.obj
import com.allternit.feature.artifacts.parseTime
import com.allternit.feature.artifacts.str
import com.allternit.core.api.launchDeleteBound as launch

/* Device pages: Device Access (DeviceAccessSettingsView) and Devices (DevicePairingView). */

/** One part of the phone a bot may use (iOS DeviceAccessKind): off until the person turns it on. */
private data class AccessKind(val id: String, val title: String, val detail: String, val permissions: List<String>)

private val ACCESS_KINDS = listOf(
    AccessKind("camera", "Camera", "Let a bot take a photo when you ask.", listOf(Manifest.permission.CAMERA)),
    AccessKind("photos", "Photos", "Let a bot look at photos you pick.", if (android.os.Build.VERSION.SDK_INT >= 33) listOf(Manifest.permission.READ_MEDIA_IMAGES) else listOf(Manifest.permission.READ_EXTERNAL_STORAGE)),
    AccessKind("location", "Location", "Let a bot know roughly where you are.", listOf(Manifest.permission.ACCESS_COARSE_LOCATION)),
    AccessKind("contacts", "Contacts", "Let a bot look up a contact.", listOf(Manifest.permission.READ_CONTACTS)),
    AccessKind("calendar", "Calendar", "Let a bot read your calendar events.", listOf(Manifest.permission.READ_CALENDAR)),
)

/** Device Access: each kind is a switch; turning one on asks Android for its permission (the iOS "iOS asks when you turn it on"). */
@Composable
internal fun DeviceAccessPage(back: () -> Unit) {
    val context = LocalContext.current
    val enabled = remember { mutableStateMapOf<String, Boolean>().apply { ACCESS_KINDS.forEach { put(it.id, SettingsPrefs.deviceAccess(context, it.id)) } } }
    val granted = remember { mutableStateMapOf<String, Boolean>() }
    fun refresh() = ACCESS_KINDS.forEach { k -> granted[k.id] = k.permissions.all { ContextCompat.checkSelfPermission(context, it) == PackageManager.PERMISSION_GRANTED } }
    var pending by remember { mutableStateOf<AccessKind?>(null) }
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { result ->
        pending?.let { k ->
            val ok = result.values.all { it }
            enabled[k.id] = ok
            SettingsPrefs.setDeviceAccess(context, k.id, ok)
        }
        pending = null
        refresh()
    }
    androidx.compose.runtime.LaunchedEffect(Unit) { refresh() }
    SPage("Device Access", tag = "settingsDeviceAccess", onBack = back) {
        SNote("Let your bots use parts of this phone. Each one is off until you turn it on, and you can turn it off at any time.")
        for (kind in ACCESS_KINDS) {
            val on = enabled[kind.id] == true
            val isGranted = granted[kind.id] == true
            SCard(Modifier.padding(top = 8.dp)) {
                SToggleRow(kind.title, "deviceAccess_${kind.id}", on, detail = kind.detail, onChange = { next ->
                    if (!next) {
                        enabled[kind.id] = false
                        SettingsPrefs.setDeviceAccess(context, kind.id, false)
                    } else if (isGranted) {
                        enabled[kind.id] = true
                        SettingsPrefs.setDeviceAccess(context, kind.id, true)
                    } else {
                        pending = kind
                        launcher.launch(kind.permissions.toTypedArray())
                    }
                })
                SDivider()
                SRow(
                    if (on && isGranted) "On. Android access allowed." else if (isGranted) "Off. Android access allowed." else "Not allowed in Android yet. Android asks when you turn it on.",
                    "deviceAccess_${kind.id}_status", chevron = false,
                )
            }
        }
        MessagesAccess()
        MacAccessSection()
        SNote("Bots reach your phone only while the Allternit app is open on it. If the app is in the background, a bot is told to ask you to open it.")
    }
}

/**
 * iOS DevicePairingView: the paired computers (`GET runtime-devices`), Remove (`DELETE runtime-devices/<id>`) and
 * Approve a device from the code `gizzi pair` shows (`runtime-pairings/code/<code>`, then `/approve` or `/deny`).
 */
@Composable
internal fun DevicePairingPage(host: SettingsHost, back: () -> Unit) {
    val scope = rememberCoroutineScope()
    val (load, reload) = rememberLoad("devices") { Net.get("runtime-devices").toLoad("load your devices") }
    var code by remember { mutableStateOf("") }
    var found by remember { mutableStateOf<kotlinx.serialization.json.JsonObject?>(null) }
    var message by remember { mutableStateOf<String?>(null) }
    var removeId by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    val normalized = code.trim().uppercase().replace(" ", "")
    // Online / Asleep / Offline, from the computers' own heartbeats. Unknown when it can't be read.
    val (presence, _) = rememberLoad("devicePresence") { Net.get("runtime-presence").toLoad("load your devices") }
    // The code comes first: the page opens with the keyboard up, once it has finished sliding in.
    val codeFocus = remember { FocusRequester() }
    LaunchedEffect(Unit) {
        kotlinx.coroutines.delay(450)
        runCatching { codeFocus.requestFocus() }
    }
    SPage("Devices", tag = "settingsDevices", onBack = back) {
        SLabel("Code from your computer")
        androidx.compose.material3.OutlinedTextField(
            value = code, onValueChange = { code = it.uppercase(); found = null }, singleLine = true, enabled = !busy,
            placeholder = { androidx.compose.material3.Text("XXXX-XXXX", color = AllternitTheme.colors.textTertiary) },
            textStyle = androidx.compose.ui.text.TextStyle(fontFamily = androidx.compose.ui.text.font.FontFamily.Monospace, fontSize = 20.sp),
            keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Characters, autoCorrectEnabled = false, imeAction = ImeAction.Done),
            modifier = Modifier.fillMaxWidth().focusRequester(codeFocus).testTag("devices_code").semantics { contentDescription = "Pairing code" },
        )
        SNote("Run `gizzi pair` on the computer to see it.")
        Row(Modifier.padding(top = 8.dp), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            if (found == null) {
                SButton(if (busy) "Looking..." else "Look up", "devices_lookup", enabled = normalized.length >= 4 && !busy) {
                    busy = true
                    message = null
                    scope.launch {
                        val r = Net.get("runtime-pairings/code/${LibraryNet.escape(normalized)}")
                        if (r is ApiResult.Ok) found = r.value.obj else message = r.friendly("look up that code")
                        busy = false
                    }
                }
            } else {
                SButton("Approve", "devices_approve", enabled = !busy) {
                    busy = true
                    scope.launch {
                        val r = Net.send("POST", "runtime-pairings/code/${LibraryNet.escape(normalized)}/approve")
                        if (r is ApiResult.Ok) { found = null; code = ""; message = "Device approved."; reload() } else message = r.friendly("approve the device")
                        busy = false
                    }
                }
                SButton("Deny", "devices_deny", destructive = true, enabled = !busy) {
                    busy = true
                    scope.launch {
                        val r = Net.send("POST", "runtime-pairings/code/${LibraryNet.escape(normalized)}/deny")
                        if (r is ApiResult.Ok) { found = null; code = ""; message = "Request denied." } else message = r.friendly("deny the request")
                        busy = false
                    }
                }
            }
        }
        found?.let { f -> SNote("${f.str("name") ?: f.str("device_name") ?: "A device"} wants to pair${systemName(f.str("platform"))?.let { " ($it)" } ?: ""}.") }
        SError(message?.takeIf { it != "Device approved." && it != "Request denied." })
        if (message == "Device approved." || message == "Request denied.") SNote(message ?: "")
        SLabel("Paired devices")
        LoadView(load, reload, "load your devices") { body ->
            // cloud-api answers `{ runtimes: [...] }`, like iOS and web read it.
            val devices = body.listUnder("runtimes").filter { it.str("status") != "revoked" }.sortedByDescending { parseTime(it.str("createdAt")) }
            val seen = (presence as? Load.Ready)?.value.listUnder("runtimes").associateBy { it.str("runtimeId") }
            if (devices.isEmpty()) {
                StateBox("No paired devices", "Install Allternit Desktop or run `gizzi pair` on a computer to connect it.", null, null, art = com.allternit.core.design.EmptyArtKind.ConnectScene)
            } else {
                // One row per physical device: the same platform + name paired again is folded into "paired N times".
                val groups = devices.filter { it.str("id") != null }.groupBy { (it.str("platform") ?: "") + "|" + (it.str("name") ?: it.str("device_name") ?: "Device") }.values.toList()
                SCard {
                    groups.forEachIndexed { i, g ->
                        val first = g.first()
                        val key = first.str("id") ?: return@forEachIndexed
                        if (i > 0) SDivider()
                        val name = first.str("name") ?: first.str("device_name") ?: "Device"
                        val detail = listOfNotNull(systemName(first.str("platform")), presenceLabel(seen[key]), if (g.size > 1) "paired ${g.size} times" else null).joinToString(" · ").ifEmpty { null }
                        SRow(name, "device_$key", detail = detail, chevron = false, onClick = { removeId = if (removeId == key) null else key },
                            trailing = { androidx.compose.material3.Text(if (removeId == key) "Close" else "Remove", color = Danger, fontSize = 14.sp) })
                        if (removeId == key) {
                            com.allternit.core.design.HoldButton("Hold to remove · can't undo", "deviceHold_$key", Modifier.padding(horizontal = 12.dp, vertical = 8.dp), danger = true) {
                                removeId = null
                                scope.launch {
                                    var failed: String? = null
                                    for (d in g) {
                                        val id = d.str("id") ?: continue
                                        val r = Net.send("DELETE", "runtime-devices/${LibraryNet.escape(id)}")
                                        if (r !is ApiResult.Ok) failed = r.friendly("remove the device")
                                    }
                                    if (failed != null) message = failed
                                    reload()
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/** "darwin-arm64" becomes "macOS": the system's name, never the build target. An unknown value is shown as it came (iOS `systemName`). */
internal fun systemName(platform: String?): String? {
    val value = platform?.lowercase()?.takeIf { it.isNotBlank() } ?: return null
    return when {
        value.startsWith("darwin") || value.startsWith("macos") -> "macOS"
        value.startsWith("win") -> "Windows"
        value.startsWith("linux") -> "Linux"
        value.startsWith("ios") || value.startsWith("iphone") -> "iOS"
        value.startsWith("android") -> "Android"
        else -> platform
    }
}

/** One `runtime-presence` row in words (iOS `presenceLabel`); null when the computer has no row. */
private fun presenceLabel(row: kotlinx.serialization.json.JsonObject?): String? {
    if (row == null) return null
    if (row.bool("online") == true) return "Online"
    val seen = parseTime(row.str("lastSeen"))
    return if (seen > 0 && System.currentTimeMillis() - seen < 86_400_000L) "Asleep" else "Offline"
}

/** `GET /api/v1/devices/capabilities` (contract device-mac, section 6). Frozen JSON names. */
internal data class MacCapability(val id: String, val enabled: Boolean, val available: Boolean, val availability: String?)
internal data class MacDevice(val serial: String, val platform: String, val name: String, val online: Boolean, val capabilities: List<MacCapability>) {
    /** "Mac" or "PC" (a Windows computer), for the words under each switch. */
    val noun: String get() = if (platform == "windows") "PC" else "Mac"
}

internal fun parseMacDevices(body: kotlinx.serialization.json.JsonElement): List<MacDevice> =
    body.listUnder("devices", "items").mapNotNull { d ->
        val serial = d.str("serial") ?: return@mapNotNull null
        val platform = d.str("platform")?.takeIf { it == "macos" || it == "windows" } ?: return@mapNotNull null
        val caps = (d["capabilities"] as? kotlinx.serialization.json.JsonObject).orEmpty().mapNotNull { (id, v) ->
            val c = v as? kotlinx.serialization.json.JsonObject ?: return@mapNotNull null
            MacCapability(
                id,
                (c["enabled"] as? kotlinx.serialization.json.JsonPrimitive)?.content == "true",
                (c["available"] as? kotlinx.serialization.json.JsonPrimitive)?.content == "true",
                c.str("availability"),
            )
        }
        MacDevice(serial, platform, d.str("name") ?: if (platform == "windows") "PC" else "Mac", (d["online"] as? kotlinx.serialization.json.JsonPrimitive)?.content == "true", caps)
    }

private fun macCapabilityTitle(id: String): String = when (id) {
    "calendar" -> "Calendar"
    "reminders" -> "Reminders"
    "location" -> "Location"
    "contacts" -> "Contacts"
    else -> id.replace('_', ' ').replaceFirstChar { it.uppercase() }
}

/**
 * "Your Mac" / "Your PC": each Mac and Windows PC with online state and its switches. A switch can be turned off here (POST set with
 * `enabled: false`); it is never turned on from the phone (the cloud answers 403 `widen_on_mac`), so an off one points
 * to Allternit Desktop.
 */
@Composable
private fun MacAccessSection() {
    val scope = rememberCoroutineScope()
    val (load, reload) = rememberLoad("macDevices") { Net.get("devices/capabilities").toLoad("load your Mac") }
    var message by remember { mutableStateOf<String?>(null) }
    LoadView(load, reload, "load your Mac") { body ->
        val macs = parseMacDevices(body)
        if (macs.isNotEmpty()) {
            SLabel(when { macs.all { it.platform == "macos" } -> "Your Mac"; macs.all { it.platform == "windows" } -> "Your PC"; else -> "Your computers" })
            for (mac in macs) {
                SCard(Modifier.padding(top = 8.dp)) {
                    SRow(mac.name, "mac_${mac.serial}", detail = if (mac.online) "Online" else "Offline", chevron = false)
                    for (cap in mac.capabilities) {
                        SDivider()
                        SToggleRow(macCapabilityTitle(cap.id), "mac_${mac.serial}_${cap.id}", cap.enabled, detail = if (cap.enabled) null else "Turn on in Allternit Desktop on your ${mac.noun}.", onChange = { next ->
                            // Turning on is never offered here; only off is sent.
                            if (!next) scope.launch {
                                val r = Net.send("POST", "devices/${LibraryNet.escape(mac.serial)}/capabilities/${LibraryNet.escape(cap.id)}/set", kotlinx.serialization.json.buildJsonObject { put("enabled", kotlinx.serialization.json.JsonPrimitive(false)) })
                                if (r is ApiResult.Ok) { message = null; reload() } else message = r.friendly("turn that off")
                            }
                        }, enabled = cap.enabled)
                    }
                }
            }
            SError(message)
        }
    }
}
