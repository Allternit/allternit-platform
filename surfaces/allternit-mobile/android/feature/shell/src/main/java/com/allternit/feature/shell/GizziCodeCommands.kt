package com.allternit.feature.shell

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.design.AllternitTheme
import com.allternit.core.design.R as DesignR
import com.allternit.feature.chat.ChatBackend
import com.allternit.feature.chat.RuntimeCall
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.put

/** One Gizzi Code `/` command (`GET /v1/command/list` → `[{name, description}]`). */
data class GizziCommand(val name: String, val description: String?)

/**
 * Gizzi Code's `/` commands for Code mode (R50; web lib/gizzi/gizzi-commands.ts). Code mode is Gizzi Code, so its
 * composer lists the runtime's commands in a "Gizzi Code" group and a sent "/name args" runs as that command.
 */
interface GizziCommandSource {
    /** The runtime's commands; [] when it can't be reached (then the menu shows no Gizzi group). */
    suspend fun list(): List<GizziCommand>

    /** Runs [command] with [arguments]; returns an error sentence, or null when the runtime took it. */
    suspend fun run(command: String, arguments: String, model: String?): String?

    /** The list read so far (the send path tells a Gizzi command from text that starts with "/"). */
    val cached: List<GizziCommand>?
}

/**
 * Reaches the Gizzi runtime on the computer through the runtime relay ([ChatBackend.runtimeJson]), the same way
 * [com.allternit.feature.chat.TerminalBrainSwitch] reaches `/v1/session/:id/terminal/model`:
 * `GET /v1/command/list` and `POST /v1/session/:gizziSessionId/command {command, arguments, model}`.
 */
class RuntimeGizziCommands(
    private val backend: ChatBackend,
    /** The runtime's session id: a bound thread's `gizziSessionId`, else the Code session's own id. */
    private val sessionId: () -> String?,
    /** The computer the session runs on (a bound thread's runtime); null = the picked computer. */
    private val runtimeId: () -> String? = { null },
) : GizziCommandSource {
    override var cached: List<GizziCommand>? = null
        private set

    override suspend fun list(): List<GizziCommand> {
        cached?.let { return it }
        val r = backend.runtimeJson("GET", "/v1/command/list", null, runtimeId())
        val rows = ((r as? RuntimeCall.Ok)?.body as? JsonArray) ?: return emptyList()
        val list = rows.mapNotNull { e ->
            val o = e as? JsonObject ?: return@mapNotNull null
            val name = (o["name"] as? JsonPrimitive)?.contentOrNull?.takeIf { it.isNotBlank() } ?: return@mapNotNull null
            GizziCommand(name, (o["description"] as? JsonPrimitive)?.contentOrNull?.takeIf { it.isNotBlank() })
        }
        cached = list
        return list
    }

    override suspend fun run(command: String, arguments: String, model: String?): String? {
        val sid = sessionId() ?: return "Start the session first, then run the command."
        val body = buildJsonObject {
            put("command", command)
            put("arguments", arguments)
            if (model != null && model.contains('/')) put("model", model)
        }.toString()
        val path = "/v1/session/${java.net.URLEncoder.encode(sid, "UTF-8").replace("+", "%20")}/command"
        return when (val r = backend.runtimeJson("POST", path, body, runtimeId())) {
            is RuntimeCall.Ok -> null
            is RuntimeCall.Http -> r.message ?: "Gizzi Code couldn't run /$command."
            is RuntimeCall.Failed -> r.message
            RuntimeCall.NoComputer -> "No computer is connected."
        }
    }
}

/** "/name args" when name is a known Gizzi command; null otherwise (web knownGizziCommand). */
internal fun knownGizziCommand(text: String, known: List<GizziCommand>?): Pair<String, String>? {
    val m = Regex("^/([\\w:-]+)(?:\\s+([\\s\\S]*))?$").find(text.trim()) ?: return null
    val name = m.groupValues[1]
    if (known?.any { it.name == name } != true) return null
    return name to m.groupValues[2].trim()
}

/** The composer's "Gizzi Code" group: shown while the field is "/" plus a prefix, picking types "/name ". */
@Composable
internal fun GizziSlashList(commands: List<GizziCommand>, text: String, onPick: (GizziCommand) -> Unit) {
    if (!text.startsWith("/") || text.contains(' ') || text.contains('\n')) return
    val prefix = text.drop(1)
    val rows = commands.filter { it.name.startsWith(prefix, ignoreCase = true) }
    if (rows.isEmpty()) return
    val c = AllternitTheme.colors
    val shape = RoundedCornerShape(14.dp)
    Column(
        Modifier.fillMaxWidth().padding(bottom = 8.dp).clip(shape).background(c.bgPanel)
            .border(BorderStroke(1.dp, c.borderSubtle), shape)
            .heightIn(max = 240.dp).verticalScroll(rememberScrollState()).testTag("gizziSlashList"),
    ) {
        Text(
            "Gizzi Code", color = c.textTertiary, fontSize = 12.sp, fontWeight = FontWeight.Medium,
            modifier = Modifier.padding(start = 14.dp, end = 14.dp, top = 10.dp, bottom = 2.dp).semantics { heading() },
        )
        rows.forEach { cmd ->
            Row(
                Modifier.fillMaxWidth().heightIn(min = 44.dp).clickable(role = Role.Button, onClickLabel = "Use /${cmd.name}") { onPick(cmd) }
                    .padding(horizontal = 14.dp, vertical = 10.dp).testTag("gizziSlashRow_${cmd.name}"),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Icon(painterResource(DesignR.drawable.ph_terminal), null, tint = c.textSecondary, modifier = Modifier.size(16.dp))
                Column(Modifier.weight(1f)) {
                    Text("/${cmd.name}", color = c.textPrimary, fontSize = 14.sp, fontFamily = FontFamily.Monospace, fontWeight = FontWeight.Bold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    cmd.description?.let { Text(it, color = c.textSecondary, fontSize = 13.sp, maxLines = 1, overflow = TextOverflow.Ellipsis) }
                }
            }
        }
    }
}
