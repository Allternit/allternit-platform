package com.allternit.feature.artifacts

import androidx.compose.runtime.getValue
import androidx.compose.runtime.setValue
import com.allternit.core.api.ApiResult
import kotlinx.serialization.json.JsonElement

/** Installed by the native shell, using ChatBackend's authenticated selected-runtime relay. No phone filesystem fallback. */
object WorkspaceRuntime {
    var accountKey by androidx.compose.runtime.mutableStateOf<String?>(null)
    var selection by androidx.compose.runtime.mutableStateOf<String?>(null)
    var resolveRuntime: (suspend () -> ApiResult<String>)? = null
    var targetedCall: (suspend (String, String, JsonElement?, String) -> ApiResult<JsonElement>)? = null
    suspend fun onRuntime(runtimeId: String?, method: String, path: String, body: JsonElement? = null): ApiResult<JsonElement> =
        if (runtimeId == null) send(method, path, body) else targetedCall?.invoke(method, "/api/v1/" + path.removePrefix("/api/v1/").trimStart('/'), body, runtimeId)
            ?: ApiResult.HttpError(503, "no_runtime", "Connect the owner computer to continue.")
    var call: (suspend (String, String, JsonElement?) -> ApiResult<JsonElement>)? = null
    suspend fun send(method: String, path: String, body: JsonElement? = null): ApiResult<JsonElement> {
        val binding = com.allternit.core.api.DeferredDeleteContext.owner.get()
        if (binding != null) {
            if (!com.allternit.core.api.DeferredDeleteContext.isCurrent(binding)) return ApiResult.HttpError(409, "delete_context_changed", "Deletion cancelled because the account or computer changed.")
            if (binding.runtime != null) return onRuntime(binding.runtime, method, path, body)
        }
        return call?.invoke(method, "/api/v1/" + path.removePrefix("/api/v1/").trimStart('/'), body)
            ?: ApiResult.HttpError(503, "no_runtime", "Connect a computer and select it to continue.")
    }
}
