package com.allternit.feature.artifacts

import android.app.job.JobInfo
import android.app.job.JobParameters
import android.app.job.JobScheduler
import android.app.job.JobService
import android.content.ComponentName
import android.content.Context
import com.allternit.core.api.ApiResult
import com.allternit.core.files.KeystoreBox
import com.allternit.core.files.SealedSecret
import kotlinx.coroutines.*
import kotlinx.serialization.json.*

/** Only personal preferences are eligible. Account binding and revision
 * are checked on the server again even if authentication changes in flight. */
internal object WorkspaceRetry {
    private const val JOB = 22023
    private val bindingPattern = Regex("[0-9a-f]{64}")
    private fun file(context: Context, binding: String): SealedSecret {
        require(bindingPattern.matches(binding))
        return SealedSecret(context, "workspace-$binding", KeystoreBox("workspace-settings", binding))
    }
    private fun prefs(c: Context) = c.getSharedPreferences("workspace-queue", Context.MODE_PRIVATE)

    @Synchronized fun discard(context: Context, binding: String) {
        file(context, binding).write(null)
        prefs(context).edit().remove(binding).apply()
    }

    @Synchronized fun keep(context: Context, id: String, change: JsonObject): Boolean = runCatching {
        val binding = requireNotNull(change.str("binding"))
        require(change.str("scope") == "preferences")
        val payload = buildJsonObject {
            put("id", id)
            put("until", System.currentTimeMillis() + 86400000L)
            put("change", change)
        }
        file(context, binding).write(payload.toString())
        prefs(context).edit().putBoolean(binding, true).apply()
        val job = JobInfo.Builder(JOB, ComponentName(context, WorkspaceRetryService::class.java))
            .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
            .setBackoffCriteria(30000L, JobInfo.BACKOFF_POLICY_EXPONENTIAL)
            .build()
        context.getSystemService(JobScheduler::class.java)?.schedule(job) == JobScheduler.RESULT_SUCCESS
    }.getOrDefault(false)

    fun pending(context: Context, binding: String?) = binding != null && prefs(context).contains(binding)

    suspend fun flush(context: Context, only: String? = null): Boolean {
        var again = false
        for (binding in prefs(context).all.keys.filter(bindingPattern::matches)) {
            currentCoroutineContext().ensureActive()
            val raw = synchronized(this) { file(context, binding).read() } ?: continue
            val entry = Json.parseToJsonElement(raw).jsonObject
            val id = entry.str("id") ?: continue
            if (only != null && only != id) continue
            val change = entry["change"].obj ?: continue
            if ((entry.num("until") ?: 0.0) > System.currentTimeMillis()) {
                val read = ArtifactsV2Client.workspace(id)
                if (read !is ApiResult.Ok) {
                    if (read is ApiResult.Network) again = true
                    continue
                }
                if (read.value.obj.str("binding") != binding || change.str("binding") != binding) continue
                val current = read.value.obj?.get("preferences").obj
                if ((current.num("revision") ?: 0.0) == change.num("revision")) {
                    if (synchronized(this) { file(context, binding).read() } != raw) continue
                    val result = ArtifactsV2Client.workspace(id, change)
                    if (result !is ApiResult.Ok) {
                        if (result is ApiResult.Network) again = true
                        continue
                    }
                } else if (current?.get("settings") != change["settings"]) continue
            }
            synchronized(this) { if (file(context, binding).read() == raw) discard(context, binding) }
        }
        return again
    }
}

class WorkspaceRetryService : JobService() {
    private var work: Job? = null
    override fun onStartJob(params: JobParameters): Boolean {
        work = CoroutineScope(Dispatchers.IO).launch {
            val retry = runCatching { WorkspaceRetry.flush(applicationContext) }.getOrDefault(true)
            if (isActive) jobFinished(params, retry)
        }
        return true
    }
    override fun onStopJob(params: JobParameters): Boolean {
        work?.cancel()
        return true
    }
}
