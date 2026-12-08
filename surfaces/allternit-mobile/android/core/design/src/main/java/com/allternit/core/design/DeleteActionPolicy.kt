package com.allternit.core.design

/** Explicit permanent actions say can't undo; ordinary record deletes always receive pre-commit cancellation. */
object DeleteActionPolicy {
    fun recoverable(title: String): Boolean {
        val action = title.lowercase().removePrefix("hold to ")
        if (action.contains("can't undo") || action.contains("can't be undone")) return false
        return listOf("delete", "remove", "forget", "discard", "reject", "unmount", "ungroup", "end and delete", "stop watch", "pause watch").any { action.startsWith(it) }
    }
}
