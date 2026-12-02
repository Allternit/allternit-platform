package com.allternit.feature.artifacts

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Button
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.allternit.core.api.ApiResult
import com.allternit.core.design.AllternitStatic
import kotlinx.coroutines.launch
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put

/** Outcome of `POST threads/:id/approve-result`. */
enum class ApproveOutcome { Approved, Stale, SignInRequired, Forbidden, Failed }

object ThreadApprovalClient {
    /** Approves a thread's current result; the server then starts the steps waiting on it. */
    suspend fun approve(threadId: String, resultRevision: Int): ApproveOutcome {
        val r = LibraryNet.send("POST", "threads/${LibraryNet.escape(threadId)}/approve-result", buildJsonObject { put("resultRevision", resultRevision) })
        if (r is ApiResult.Ok) return ApproveOutcome.Approved
        val http = r as? ApiResult.HttpError ?: return ApproveOutcome.Failed
        return when {
            http.status == 409 -> ApproveOutcome.Stale
            http.status == 403 && (http.message.orEmpty() + http.code.orEmpty()).contains("signed-in owner", ignoreCase = true) -> ApproveOutcome.SignInRequired
            http.status == 403 -> ApproveOutcome.Forbidden
            else -> ApproveOutcome.Failed
        }
    }
}

/** "n step(s) start after this" line shared by the project cards and the open thread screen. */
fun approvalWaitingLine(dependents: Int): String =
    if (dependents <= 0) "Waiting for your approval: steps start after this"
    else "Waiting for your approval: $dependents step${if (dependents == 1) "" else "s"} start after this"

/**
 * The Approve button for a thread whose current result an approval edge waits on. [onChanged]
 * runs after a success or a 409 so the caller reloads the thread list and shows the current state.
 */
@Composable
fun ThreadApprovalBar(threadId: String, resultRevision: Int, dependents: Int, onChanged: () -> Unit = {}) {
    val scope = rememberCoroutineScope()
    var busy by remember(threadId, resultRevision) { mutableStateOf(false) }
    var done by remember(threadId, resultRevision) { mutableStateOf(false) }
    var signIn by remember(threadId) { mutableStateOf(false) }
    var error by remember(threadId, resultRevision) { mutableStateOf<String?>(null) }
    Column(Modifier.fillMaxWidth().testTag("threadApproval"), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(if (done) "Approved. The next steps are starting." else approvalWaitingLine(dependents), color = AllternitStatic.StatusWarning, fontSize = 12.5.sp)
        if (!done) {
            Button(
                enabled = !busy && !signIn,
                modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp).testTag("threadApproveButton"),
                onClick = {
                    busy = true; error = null
                    scope.launch {
                        when (ThreadApprovalClient.approve(threadId, resultRevision)) {
                            ApproveOutcome.Approved -> { done = true; onChanged() }
                            ApproveOutcome.Stale -> { error = "This result changed. Check the latest and approve again."; onChanged() }
                            ApproveOutcome.SignInRequired -> { signIn = true; error = "Sign in as the project owner to approve." }
                            ApproveOutcome.Forbidden -> error = "Only the owner can approve this step."
                            ApproveOutcome.Failed -> error = "Couldn't approve. Check your connection and try again."
                        }
                        busy = false
                    }
                },
            ) { Text(if (signIn) "Sign in to approve" else if (busy) "Approving…" else "Approve") }
        }
        error?.let { Text(it, color = AllternitStatic.StatusError, fontSize = 12.sp, modifier = Modifier.padding(top = 2.dp)) }
    }
}
