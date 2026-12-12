package com.allternit.feature.projects

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.Base64
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.Alignment
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.*
import androidx.compose.ui.unit.dp
import com.allternit.core.api.FeatureFlags
import com.allternit.feature.artifacts.*
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.*
import java.io.ByteArrayOutputStream

/** One in-memory state for drawer and Projects. No state crosses accounts. */
internal object WorkspaceSpaces {
    private var current: ProjectSpacesState? = null
    fun state(context: Context, account: String?): ProjectSpacesState {
        if (current?.accountKey != account || current == null) {
            val prefs = context.applicationContext.getSharedPreferences("allternit.workspaces", Context.MODE_PRIVATE)
            val key = "selected." + android.net.Uri.encode(account ?: "signed-out")
            current = ProjectSpacesState(account, if (account == null) "private" else prefs.getString(key, "private") ?: "private") { id ->
                if (account != null && account == WorkspaceRuntime.accountKey) prefs.edit().putString(key, id).apply()
            }
        }
        return current!!
    }
}

@Composable
private fun WorkspaceLogo(name: String, logo: String?, color: String? = null, size: Dp = 28.dp) {
    val bitmap = remember(logo) {
        if (logo == null || logo.length > 65_536 || !(logo.startsWith("data:image/png;base64,") || logo.startsWith("data:image/jpeg;base64,"))) null
        else runCatching {
            val bytes = Base64.decode(logo.substringAfter(','), Base64.DEFAULT)
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
            if (bounds.outWidth !in 1..1024 || bounds.outHeight !in 1..1024) null else BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
        }.getOrNull()
    }
    val tint = runCatching { Color(android.graphics.Color.parseColor(color ?: "#5c5c5a")) }.getOrDefault(Color.Gray)
    Box(Modifier.size(size).clip(RoundedCornerShape(size * 0.27f)).background(tint)) {
        if (bitmap != null) Image(bitmap.asImageBitmap(), contentDescription = null, modifier = Modifier.fillMaxSize())
        else Text(name.take(1).uppercase(), color = Color.White, fontSize = (size.value * 0.48f).sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.align(Alignment.Center))
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun WorkspaceSpaceSwitcher(onProjects: () -> Unit) {
    val context = LocalContext.current
    val account = WorkspaceRuntime.accountKey
    if (account == null || !FeatureFlags.isOn(context, FeatureFlags.SPACES)) return
    val state = remember(account) { WorkspaceSpaces.state(context, account) }
    val scope = rememberCoroutineScope()
    var menu by remember(account) { mutableStateOf(false) }
    var editor by remember(account) { mutableStateOf(false) }
    var editing by remember(account) { mutableStateOf<JsonObject?>(null) }
    val current = state.spaces.firstOrNull { it.str("id") == state.selected }
    ProjectSpacesFreshness(state, enabled = true)
    Column(Modifier.fillMaxWidth().padding(horizontal = 8.dp)) {
        Box {
            TextButton(onClick = { menu = true }, colors = ButtonDefaults.textButtonColors(contentColor = MaterialTheme.colorScheme.onSurface), modifier = Modifier.fillMaxWidth().heightIn(min = 44.dp).semantics { contentDescription = "Switch workspace: ${current.str("name") ?: "Unavailable"}" }) {
                WorkspaceLogo(current.str("name") ?: "Workspace", current.str("logo"), current.str("color"), size = 26.dp)
                Spacer(Modifier.width(8.dp)); Text(current.str("name") ?: if (state.busy) "Loading workspace…" else "Workspace unavailable", modifier = Modifier.weight(1f), maxLines = 1)
                Text("⌄")
            }
            if (menu) ModalBottomSheet(onDismissRequest = { menu = false }, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = true)) {
                Column(Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 12.dp).padding(bottom = 24.dp)) {
                    Text("Spaces · Beta", style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(12.dp))
                    state.spaces.forEach { space -> TextButton(enabled = !state.busy, colors = ButtonDefaults.textButtonColors(contentColor = MaterialTheme.colorScheme.onSurface), onClick = {
                        state.selected = space.str("id") ?: "private"; state.folder = null; menu = false; onProjects()
                    }, modifier = Modifier.fillMaxWidth().heightIn(min = 56.dp)) {
                        WorkspaceLogo(space.str("name") ?: "Space", space.str("logo"), space.str("color"), 30.dp)
                        Spacer(Modifier.width(12.dp)); Column(Modifier.weight(1f)) {
                            Text(space.str("name") ?: "Space", maxLines = 1, overflow = TextOverflow.Ellipsis)
                            Text(if (space.str("kind") == "private") "Only you" else if (space.str("role") == "owner") "Owner" else "Member", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                        if (state.selected == space.str("id")) Text("✓")
                    } }
                    if (state.spaces.none { it.str("id") == "private" }) TextButton(onClick = { state.selected = "private"; menu = false; onProjects() }) { Text("Open Private on this device") }
                    if (state.error != null) TextButton(onClick = { menu = false; scope.launch { state.load() } }) { Text("Retry workspaces") }
                    HorizontalDivider(Modifier.padding(vertical = 6.dp))
                    TextButton(enabled = state.ready && !state.busy, onClick = { menu = false; editing = null; editor = true }, modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp)) { Text("New Space", modifier = Modifier.fillMaxWidth()) }
                    if (current.str("role") == "owner") TextButton(enabled = state.ready && !state.busy, onClick = { menu = false; editing = current; editor = true }, modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp)) { Text("Edit this Space", modifier = Modifier.fillMaxWidth()) }
                    Text("Switching opens that Space's projects. Chats, bots and tools stay with your account.", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(12.dp))
                }
            }
        }
    }
    if (editor) WorkspaceIdentityEditor(state, editing, onClose = { editor = false }, onSaved = { editor = false; onProjects() })
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
internal fun WorkspaceIdentityEditor(state: ProjectSpacesState, space: JsonObject?, onClose: () -> Unit, onSaved: () -> Unit) {
    var name by remember(space) { mutableStateOf(space.str("name") ?: "") }
    var color by remember(space) { mutableStateOf(space.str("color") ?: "#5c5c5a") }
    var logo by remember(space) { mutableStateOf(space.str("logo") ?: "") }
    var reading by remember { mutableStateOf(false) }
    var saving by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.GetContent()) { uri ->
        if (uri != null) scope.launch {
            reading = true
            try {
                val encoded = withContext(Dispatchers.IO) {
                    val bytes = context.contentResolver.openInputStream(uri)?.use { input ->
                        val out = ByteArrayOutputStream(); val buffer = ByteArray(8192)
                        while (out.size() <= 5 * 1024 * 1024) {
                            val count = input.read(buffer, 0, minOf(buffer.size, 5 * 1024 * 1024 + 1 - out.size()))
                            if (count < 0) break
                            out.write(buffer, 0, count)
                        }
                        out.toByteArray() } ?: throw IllegalArgumentException("Could not open the image.")
                    require(bytes.size <= 5 * 1024 * 1024) { "Choose an image under 5 MB." }
                    val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
                    BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
                    require(bounds.outWidth > 0 && bounds.outHeight > 0) { "Choose a PNG, JPEG or WebP image." }
                    val options = BitmapFactory.Options().apply { inSampleSize = maxOf(bounds.outWidth / 128, bounds.outHeight / 128, 1) }
                    val bitmap = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, options) ?: throw IllegalArgumentException("Could not decode the image.")
                    try {
                        val ratio = minOf(96f / bitmap.width, 96f / bitmap.height)
                        val small = Bitmap.createScaledBitmap(bitmap, maxOf(1, (bitmap.width * ratio).toInt()), maxOf(1, (bitmap.height * ratio).toInt()), true)
                        val output = ByteArrayOutputStream()
                        small.compress(Bitmap.CompressFormat.PNG, 100, output)
                        if (small !== bitmap) small.recycle()
                        val value = "data:image/png;base64," + Base64.encodeToString(output.toByteArray(), Base64.NO_WRAP)
                        require(value.length <= 65_536) { "Choose a simpler logo." }
                        value
                    } finally { bitmap.recycle() }
                }
                if (state.accountKey == WorkspaceRuntime.accountKey) { logo = encoded; error = null }
            } catch (e: Exception) { error = e.message ?: "Could not read the logo." }
            finally { reading = false }
        }
    }
    val tones = listOf("Neutral" to "#5c5c5a", "Ink" to "#1f1e1d", "Slate" to "#4a5260", "Blue" to "#2d5bd0", "Green" to "#2f7a57", "Plum" to "#6a4c9c", "Red" to "#b3443b")
    val dirty = space == null || name.trim() != space.str("name") || color.lowercase() != space.str("color")?.lowercase() || logo != (space.str("logo") ?: "")
    val canSave = !state.busy && state.ready && !saving && !reading && dirty && name.isNotBlank()
    fun save() {
        if (!canSave) return
        saving = true
        scope.launch {
            try {
                if (state.spaces.firstOrNull { it.str("kind") == "private" }?.get("identity_version")?.jsonPrimitive?.intOrNull != 1) {
                    error = "Update the workspace service before saving names and logos."
                    return@launch
                }
                val path = space.str("id")?.let { "spaces/${LibraryNet.escape(it)}" } ?: "spaces"
                val ok = state.change(if (space == null) "POST" else "PATCH", path, buildJsonObject { put("name", name.trim()); put("color", color); put("logo", logo) })
                if (ok && state.accountKey == WorkspaceRuntime.accountKey) onSaved()
            } catch (e: Exception) { error = e.message ?: "Could not save the workspace." }
            finally { saving = false }
        }
    }
    androidx.compose.ui.window.Dialog(onDismissRequest = { if (!saving) onClose() }, properties = androidx.compose.ui.window.DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false, dismissOnBackPress = !saving, dismissOnClickOutside = false)) {
        Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.surface) {
            Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding().imePadding()) {
                Row(Modifier.fillMaxWidth().heightIn(min = 52.dp).padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                    TextButton(enabled = !saving, onClick = onClose, colors = ButtonDefaults.textButtonColors(contentColor = MaterialTheme.colorScheme.onSurfaceVariant)) { Text("Cancel") }
                    Text(if (space == null) "New Space" else "Space", modifier = Modifier.weight(1f), textAlign = androidx.compose.ui.text.style.TextAlign.Center, style = MaterialTheme.typography.titleSmall)
                    TextButton(enabled = canSave, onClick = ::save, colors = ButtonDefaults.textButtonColors(contentColor = MaterialTheme.colorScheme.onSurface)) { Text(if (saving) "Saving…" else if (space == null) "Create" else "Save") }
                }
                SpaceStudioDrawer(name.ifBlank { "Untitled Space" }, color, logo)
                Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 22.dp).padding(top = 22.dp, bottom = 30.dp)) {
                    val headingInk = MaterialTheme.colorScheme.onSurface
                    val headingMuted = MaterialTheme.colorScheme.onSurfaceVariant
                    Text(buildAnnotatedString {
                        withStyle(SpanStyle(color = headingInk)) { append(if (space == null) "Name your new Space. " else if (space.str("kind") == "private") "Name your Personal Space. " else "Name your Space. ") }
                        withStyle(SpanStyle(color = headingMuted)) { append(if (space.str("kind") == "private") "Only you see it." else "This is how you and its members will see it.") }
                    }, fontSize = 22.sp, lineHeight = 28.sp, fontWeight = FontWeight.SemiBold)
                    Row(Modifier.padding(top = 22.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                        Box(Modifier.size(44.dp).clip(RoundedCornerShape(12.dp)).clickable(enabled = !saving && !reading, onClickLabel = "Upload a Space logo") { picker.launch("image/*") }.semantics { contentDescription = "Upload a Space logo" }) { WorkspaceLogo(name.ifBlank { "Space" }, logo, color, 44.dp) }
                        Column {
                            Text("Space logo", style = MaterialTheme.typography.labelLarge)
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                TextButton(enabled = !saving && !reading, onClick = { picker.launch("image/*") }, colors = ButtonDefaults.textButtonColors(contentColor = MaterialTheme.colorScheme.onSurfaceVariant)) { Text(if (reading) "Preparing logo…" else if (logo.isEmpty()) "Upload" else "Replace") }
                                if (logo.isNotEmpty()) { Text("·", color = MaterialTheme.colorScheme.onSurfaceVariant); TextButton(enabled = !saving && !reading, onClick = { logo = "" }, colors = ButtonDefaults.textButtonColors(contentColor = MaterialTheme.colorScheme.onSurfaceVariant)) { Text("Remove") } }
                            }
                        }
                    }
                    Row(Modifier.fillMaxWidth().padding(top = 20.dp), horizontalArrangement = Arrangement.SpaceBetween) { Text("Name", style = MaterialTheme.typography.labelLarge); if (name.length >= 64) Text("${name.length}/80", style = MaterialTheme.typography.bodySmall) }
                    OutlinedTextField(name, { name = it.take(80) }, placeholder = { Text("Name this Space") }, enabled = !saving, singleLine = true, shape = RoundedCornerShape(9.dp), modifier = Modifier.fillMaxWidth().semantics { contentDescription = "Space name" })
                    Text("Color · used when there is no logo", style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(top = 20.dp))
                    androidx.compose.foundation.layout.FlowRow(Modifier.padding(top = 8.dp), horizontalArrangement = Arrangement.spacedBy(0.dp)) {
                        tones.forEach { (label, value) ->
                            Box(Modifier.size(44.dp).clip(CircleShape).clickable(enabled = !saving) { color = value }.semantics { contentDescription = label; selected = color.lowercase() == value }, contentAlignment = Alignment.Center) {
                                val tint = Color(android.graphics.Color.parseColor(value))
                                Box(Modifier.size(28.dp).background(tint, CircleShape))
                                if (color.lowercase() == value) Box(Modifier.size(36.dp).border(1.5.dp, MaterialTheme.colorScheme.onSurface, CircleShape))
                            }
                        }
                    }
                    (error ?: state.error)?.let { Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(top = 12.dp).semantics { liveRegion = LiveRegionMode.Polite }) }
                    Text("Projects and shared artifacts live in a Space. Chats, bots, tools and settings stay with your account.", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(top = 20.dp))
                }
            }
        }
    }
}

/** Noninteractive cropped projection of the drawer; no sample names or projects. */
@Composable
private fun SpaceStudioDrawer(name: String, color: String, logo: String) {
    val ink = MaterialTheme.colorScheme.onSurface
    Box(Modifier.fillMaxWidth().height(168.dp).clipToBounds().background(ink.copy(alpha = 0.04f)).clearAndSetSemantics { }) {
        Column(Modifier.padding(start = 28.dp, top = 18.dp).width(260.dp).height(320.dp).clip(RoundedCornerShape(26.dp)).background(MaterialTheme.colorScheme.surface).border(1.dp, ink.copy(alpha = 0.08f), RoundedCornerShape(26.dp)).padding(top = 18.dp)) {
            com.allternit.core.design.PixelWordmark(height = 14.dp, modifier = Modifier.padding(horizontal = 22.dp))
            Row(Modifier.fillMaxWidth().heightIn(min = 48.dp).padding(horizontal = 20.dp), verticalAlignment = Alignment.CenterVertically) { WorkspaceLogo(name, logo, color, 26.dp); Spacer(Modifier.width(12.dp)); Text(name, modifier = Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis, fontWeight = FontWeight.SemiBold); Text("⌄") }
            Row(Modifier.heightIn(min = 44.dp).padding(horizontal = 22.dp), verticalAlignment = Alignment.CenterVertically) { Icon(painterResource(com.allternit.core.design.R.drawable.ph_folder), null, modifier = Modifier.size(18.dp)); Spacer(Modifier.width(12.dp)); Text("Projects") }
            Row(Modifier.heightIn(min = 44.dp).padding(horizontal = 22.dp), verticalAlignment = Alignment.CenterVertically) { Icon(painterResource(com.allternit.core.design.R.drawable.ph_squares_four), null, modifier = Modifier.size(18.dp)); Spacer(Modifier.width(12.dp)); Text("Artifacts") }
        }
    }
}
