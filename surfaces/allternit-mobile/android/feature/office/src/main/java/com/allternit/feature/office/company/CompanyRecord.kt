package com.allternit.feature.office.company

import com.allternit.feature.artifacts.arr
import com.allternit.feature.artifacts.obj
import com.allternit.feature.artifacts.str
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.util.Base64
import java.util.UUID
import java.util.zip.GZIPInputStream
import java.util.zip.GZIPOutputStream
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/*
 * The company, saved in the person's Allternit account (web src/views/office/company/store.ts). One account project
 * row holds the whole record, packed (gzip, base64) inside its metadata. The record is always edited as the raw JSON
 * tree: a field this app does not know stays exactly as another surface wrote it.
 */

internal val EMPTY_OBJECT = JsonObject(emptyMap())

/** A copy with [key] set; null removes it. Every other field stays. */
internal fun JsonObject.with(key: String, value: JsonElement?): JsonObject =
    JsonObject(LinkedHashMap(this).apply { if (value == null) remove(key) else put(key, value) })

internal fun JsonObject.with(key: String, value: String): JsonObject = with(key, JsonPrimitive(value))

internal fun JsonObject.section(key: String): JsonObject = this[key] as? JsonObject ?: EMPTY_OBJECT

internal fun JsonObject.items(key: String): List<JsonElement> = (this[key] as? JsonArray).orEmpty()

internal fun JsonElement?.textOrNull(): String? = (this as? JsonPrimitive)?.takeIf { it !is JsonNull && it.isString }?.content

internal fun List<JsonElement>.toJson() = JsonArray(this)

internal object CompanyPack {
    /** The account keeps 64 KiB per row, and the packed record needs a little room around it. */
    const val MAX_PACKED = 62_000

    fun pack(company: JsonObject): String {
        val out = ByteArrayOutputStream()
        GZIPOutputStream(out).use { it.write(company.toString().toByteArray(Charsets.UTF_8)) }
        return Base64.getEncoder().encodeToString(out.toByteArray())
    }

    /** Throws when [packed] is not a company record, so a record this app cannot read is never written over. */
    fun unpack(packed: String): JsonObject {
        val text = GZIPInputStream(ByteArrayInputStream(Base64.getDecoder().decode(packed.trim()))).use { it.readBytes().toString(Charsets.UTF_8) }
        return Json.parseToJsonElement(text) as? JsonObject ?: throw IllegalArgumentException("The record is not a company.")
    }
}

/** The company as this device holds it: the account row it came from, its revision, and whether it still has to be saved. */
internal data class Kept(val id: String?, val rev: String?, val dirty: Boolean, val company: JsonObject) {
    fun json(): JsonObject = buildJsonObject {
        put("id", id?.let { JsonPrimitive(it) } ?: JsonNull)
        put("rev", rev?.let { JsonPrimitive(it) } ?: JsonNull)
        put("dirty", dirty)
        put("company", company)
    }

    companion object {
        fun from(text: String): Kept? = runCatching {
            val o = Json.parseToJsonElement(text) as JsonObject
            Kept(o.str("id"), o.str("rev"), (o["dirty"] as? JsonPrimitive)?.booleanOrNull == true, o["company"] as JsonObject)
        }.getOrNull()
    }
}

/** One call to `account-projects`. Status 0 means it could not be reached. */
internal data class AccountReply(val status: Int, val body: JsonElement? = null) {
    val ok: Boolean get() = status in 200..299
}

internal fun interface AccountCalls {
    suspend fun call(method: String, path: String, body: JsonObject?): AccountReply
}

internal sealed interface CompanyLoad {
    /** [kept] is null when the account has no company yet. */
    data class Ok(val kept: Kept?) : CompanyLoad
    data class Failed(val status: Int) : CompanyLoad
}

internal enum class SaveProblem { Offline, SignIn, Big, Changed, Failed }

internal sealed interface CompanySave {
    data class Ok(val id: String, val rev: String) : CompanySave
    data class Failed(val why: SaveProblem) : CompanySave
}

/** The account's row for one workspace: [org] is the organization id, or `personal`. */
internal class CompanyAccount(private val org: String, private val calls: AccountCalls) {
    private data class Found(val status: Int, val ok: Boolean, val row: JsonObject?)

    /** Its own read, without the filter that keeps this row out of the bot and project lists. */
    private suspend fun find(): Found {
        val r = calls.call("GET", "?kind=bot", null)
        val rows = (r.body.obj?.get("projects").arr).orEmpty().mapNotNull { it as? JsonObject }
        // A 2xx without the list is a broken answer, not an account with no company: saving on it would make a second row.
        val listed = r.ok && r.body.obj?.get("projects") is JsonArray
        return Found(if (r.ok && !listed) 502 else r.status, listed, rows.firstOrNull { it.str("deleted_at") == null && metadata(it).str("officeCompany") == org })
    }

    /** Throws when the saved record cannot be read. */
    suspend fun load(): CompanyLoad {
        val at = find()
        if (!at.ok) return CompanyLoad.Failed(at.status)
        val row = at.row ?: return CompanyLoad.Ok(null)
        val packed = metadata(row)["officeData"].textOrNull() ?: return CompanyLoad.Ok(null)
        return CompanyLoad.Ok(Kept(row.str("id"), revOf(row), false, CompanyPack.unpack(packed)))
    }

    /** Writes the record. [SaveProblem.Changed] means another device saved since [Kept.rev]; nothing is written then. */
    suspend fun save(kept: Kept): CompanySave {
        val packed = CompanyPack.pack(kept.company)
        if (packed.length > CompanyPack.MAX_PACKED) return CompanySave.Failed(SaveProblem.Big)
        val at = find()
        if (!at.ok) return CompanySave.Failed(problemOf(at.status))
        if (at.row != null && revOf(at.row) != kept.rev) return CompanySave.Failed(SaveProblem.Changed)
        val rev = "${System.currentTimeMillis().toString(36)}-${UUID.randomUUID().toString().take(6)}"
        val metadata = buildJsonObject { put("officeCompany", org); put("officeRev", rev); put("officeData", packed); put("archived", true) }
        val title = "${kept.company.str("name")?.takeIf { it.isNotEmpty() } ?: "Your company"} (Office)".take(200)
        val id = at.row?.str("id")
        val r = if (id != null) {
            calls.call("PATCH", "/$id", buildJsonObject { put("title", title); put("metadata", metadata) })
        } else {
            calls.call("POST", "", buildJsonObject { put("kind", "bot"); put("title", title); put("description", "Your company in Office"); put("metadata", metadata) })
        }
        if (!r.ok) return CompanySave.Failed(problemOf(r.status))
        return CompanySave.Ok(id ?: (r.body.obj?.get("project").obj?.str("id") ?: r.body.obj.str("id")).orEmpty(), rev)
    }

    companion object {
        /** The metadata object, whichever shape the server sent. */
        fun metadata(row: JsonObject): JsonObject = when (val raw = row["metadata"]) {
            is JsonObject -> raw
            is JsonPrimitive -> raw.textOrNull()?.let { runCatching { Json.parseToJsonElement(it) as? JsonObject }.getOrNull() } ?: EMPTY_OBJECT
            else -> EMPTY_OBJECT
        }

        private fun revOf(row: JsonObject): String? = metadata(row)["officeRev"].textOrNull()

        private fun problemOf(status: Int) = when (status) { 0 -> SaveProblem.Offline; 401 -> SaveProblem.SignIn; else -> SaveProblem.Failed }
    }
}

/** A company nobody has set up yet (web live.tsx `blank`). */
internal fun blankCompany(you: String): JsonObject = buildJsonObject {
    put("seats", buildJsonArray {
        add(buildJsonObject {
            put("id", "you"); put("title", "Owner"); put("boss", JsonNull)
            put("holder", buildJsonObject { put("kind", "person"); put("name", you); put("you", true) })
        })
    })
    put("names", EMPTY_OBJECT); put("joined", JsonArray(emptyList())); put("over", EMPTY_OBJECT); put("rules", EMPTY_OBJECT)
    put("renewals", JsonArray(emptyList())); put("docs", JsonArray(emptyList())); put("crew", EMPTY_OBJECT)
    put("leaveOut", buildJsonObject { put("bank", true); put("id", true); put("pay", true); put("health", true) })
    put("brains", buildJsonObject {
        put("main", buildJsonObject {
            put("name", "Company brain"); put("home", "company")
            put("kinds", buildJsonObject { put("Company", buildJsonObject { put("p", JsonArray(listOf(JsonPrimitive("Name")))); put("must", JsonNull) }) })
            put("s", JsonArray(emptyList()))
            put("n", buildJsonObject { put("company", buildJsonArray { add(JsonPrimitive("Your company")); add(JsonPrimitive("Company")); add(JsonPrimitive("all")); add(JsonArray(emptyList())) }) })
            put("l", JsonArray(emptyList()))
        })
    })
}
