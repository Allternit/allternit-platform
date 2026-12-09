package com.allternit.feature.projects

import com.allternit.feature.artifacts.WorkspaceRuntime
import kotlinx.serialization.json.JsonElement

/** Project runtime data follows the same selected-computer/auth transport as the native composer. */
internal object ProjectRuntime {
    suspend fun get(path: String) = WorkspaceRuntime.send("GET", path)
    suspend fun send(method: String, path: String, body: JsonElement? = null) = WorkspaceRuntime.send(method, path, body)
}
