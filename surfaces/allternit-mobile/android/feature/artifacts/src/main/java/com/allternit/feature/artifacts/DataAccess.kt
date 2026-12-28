package com.allternit.feature.artifacts

import com.allternit.core.api.ApiResult
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonPrimitive

// "Who can reach this": who can read and change the data an app keeps (platform #4027; the web twin is ai #1865,
// src/lib/apps/data-access-api.ts, same words). The server answers with counts and names, never a stored value.

/** One kind of data an app keeps, with who can read and write it: invited, owner, self, workspace, anyone or nobody. */
internal data class DataResource(
    val id: String, val enabled: Boolean, val editable: Boolean, val read: String, val write: String,
    val entries: Long?, val people: Long?, val fields: List<String>, val fieldsTruncated: Boolean,
)

internal data class DataAccess(val visibility: String, val resources: List<DataResource>) {
    companion object {
        fun parse(e: JsonElement?): DataAccess? {
            val o = e.obj ?: return null
            if (o["resources"].arr == null) return null
            return DataAccess(o.str("visibility") ?: "private", o.list("resources").mapNotNull { r ->
                DataResource(
                    r.str("id") ?: return@mapNotNull null, r.bool("enabled") == true, r.bool("editable") == true,
                    r.str("read").orEmpty(), r.str("write").orEmpty(), r.long("entries"), r.long("people"),
                    r["fields"].arr.orEmpty().mapNotNull { f -> (f as? JsonPrimitive)?.takeIf { it.isString }?.content },
                    r.bool("fields_truncated") == true,
                )
            })
        }
    }
}

/** One line of the Rules box. */
internal data class ReachRule(
    val resource: String,
    /** read or write. */
    val action: String,
    val label: String,
    val who: String,
    val audience: String,
    /** The owner can change this rule here. */
    val editable: Boolean,
) {
    val key: String get() = "$resource:$action"

    /** Reachable by anyone, with no sign-in. The only thing drawn in red. */
    val open: Boolean get() = audience == "anyone"
}

/** Who `invited` is right now: everyone the app is shared with. */
internal fun invitedLabel(visibility: String): String = when (visibility) {
    "org" -> "Your organization"
    "link" -> "Signed-in people with the link"
    "people" -> "People you invited"
    else -> "People you share it with"
}

internal fun audienceLabel(audience: String, visibility: String): String = when (audience) {
    "invited" -> invitedLabel(visibility)
    "owner" -> "Only you"
    "self" -> "Only that person"
    "workspace" -> "Your business workspace"
    "anyone" -> "Anyone"
    "nobody" -> "Nobody"
    else -> "Not known"
}

private val RULE_LABELS: Map<String, List<Pair<String, String>>> = mapOf(
    "shared_data" to listOf("read" to "Read shared data", "write" to "Change shared data"),
    "personal_data" to listOf("read" to "Read personal data"),
    "form_answers" to listOf("write" to "Send the form", "read" to "Read form answers"),
    "site" to listOf("read" to "Open the website"),
)

/** Storage the app doesn't use and that holds nothing is not worth a row. */
internal fun shownResources(access: DataAccess): List<DataResource> =
    access.resources.filter { it.id in RULE_LABELS && (it.enabled || (it.entries ?: 0) > 0 || it.id == "form_answers" || it.id == "site") }

internal fun reachRules(access: DataAccess): List<ReachRule> = shownResources(access).flatMap { r ->
    RULE_LABELS[r.id].orEmpty().map { (action, label) ->
        val audience = if (action == "read") r.read else r.write
        ReachRule(r.id, action, label, audienceLabel(audience, access.visibility), audience, r.editable)
    }
}

internal fun describeAccessError(r: ApiResult<*>): String = when {
    r is ApiResult.Network -> "You appear to be offline."
    r is ApiResult.HttpError && r.code == "person_required" -> "Only you can change this, and this device can’t prove it’s you. Sign in at ai.allternit.com and change it there."
    r is ApiResult.HttpError && r.status == 401 -> "Sign in to see who can reach this."
    // The route itself is missing, as opposed to the server's own NOT_FOUND.
    r is ApiResult.HttpError && r.status == 404 && r.code == null -> "This isn’t available yet. Try again after the next Allternit update."
    r is ApiResult.HttpError && r.status == 404 -> "Only the owner of this app can see this."
    else -> "That didn’t work. Try again."
}

/** [access] is the server's last answer, or null when it could not be read. [error] is null when every rule was saved. */
internal data class AccessChange(val access: DataAccess?, val error: String?)

/**
 * Gives [actions] of the shared data to [audience], one call each ("Only me" is two). When one fails, another may already
 * be saved, and after a lost connection even the failed one may be: ask the server again, and never guess what it holds.
 */
internal suspend fun changeAccess(
    actions: List<String>, audience: String,
    set: suspend (action: String, audience: String) -> ApiResult<DataAccess>,
    read: suspend () -> ApiResult<DataAccess>,
): AccessChange {
    var access: DataAccess? = null
    for (action in actions) {
        val r = set(action, audience)
        if (r is ApiResult.Ok) {
            access = r.value
            continue
        }
        val now = read()
        return if (now is ApiResult.Ok) AccessChange(now.value, "${describeAccessError(r)} The rules below are what is saved.")
        else AccessChange(null, "${describeAccessError(r)} We couldn’t check which rules are saved.")
    }
    return AccessChange(access, null)
}
