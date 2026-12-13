package com.allternit.core.design

import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.widthIn
import androidx.compose.ui.unit.dp
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier

/** Shared native destructive confirmation. The content identifies the action; the hold is its only activation. */
@Composable
fun HoldDeleteButton(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    irreversible: Boolean = false,
    localCancellationKey: String? = null,
    localTitle: String = "Remove item",
    content: @Composable RowScope.() -> Unit,
) {
    Column(modifier.widthIn(max = 280.dp)) {
        Row { content() }
        if (localCancellationKey != null && !irreversible) LocalDeleteAction(localTitle, localCancellationKey, enabled = enabled, onCommit = onClick)
        else if (!irreversible) RecordDeleteAction("Delete item", "holdDeleteConfirm", enabled = enabled, onCommit = onClick)
        else HoldButton("Hold to confirm · can't undo", "holdDeleteConfirm", enabled = enabled, danger = true, deferDelete = false, onHeld = onClick)
    }
}
