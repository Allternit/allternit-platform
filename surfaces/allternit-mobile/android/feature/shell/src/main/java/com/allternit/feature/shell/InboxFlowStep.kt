package com.allternit.feature.shell

import androidx.compose.runtime.Composable
import com.allternit.feature.automation.AutomationReviewSheet

/** A step of a task that waits for a yes (`subkind` flow_step). Its row only opens the review; it never approves. */
internal val InboxItem.isFlowStep: Boolean get() = subkind == "flow_step"

/** The review of Automation Tasks, opened from the inbox. The row goes once it is answered. */
@Composable
internal fun FlowStepReview(item: InboxItem, store: InboxStore, onClose: () -> Unit) {
    AutomationReviewSheet(backend = store.backend, approvalId = item.holdId, onAnswered = { store.removeLocally(item.id) }, onClose = onClose)
}
