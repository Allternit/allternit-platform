package com.allternit.core.api

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Job
import kotlinx.coroutines.asContextElement
import kotlinx.coroutines.launch
import kotlin.coroutines.CoroutineContext
import kotlin.coroutines.EmptyCoroutineContext

/** Captured before the cancellation window, rechecked before the callback and every resulting HTTP request. */
data class DeleteOwner(val account: String?, val runtime: String?, val epoch: Long)
object DeferredDeleteContext {
    @Volatile var current = DeleteOwner(null, null, 0)
    val owner = ThreadLocal<DeleteOwner?>()
    @Volatile var accountLookup: (() -> String?)? = null
    @Volatile var runtimeLookup: (() -> String?)? = null
    fun isCurrent(expected: DeleteOwner) = expected == current && expected.epoch == DeletionReceipts.epoch() &&
        (accountLookup?.let { it() == expected.account } ?: true) && (runtimeLookup?.let { it() == expected.runtime } ?: true)
    fun <T> commit(expected: DeleteOwner, action: () -> T): T? {
        if (!isCurrent(expected)) return null
        val previous = owner.get()
        owner.set(expected)
        return try { action() } finally { owner.set(previous) }
    }
}
/** A request constructed by a callback whose single pre-commit window already completed. */
data class DeferredDeleteConfirmed(val owner: DeleteOwner)

/** Like launch, retaining the confirmed delete binding even when the caller launches in a remembered/ViewModel scope. */
fun CoroutineScope.launchDeleteBound(context: CoroutineContext = EmptyCoroutineContext, start: CoroutineStart = CoroutineStart.DEFAULT, block: suspend CoroutineScope.() -> Unit): Job {
    val binding = DeferredDeleteContext.owner.get()
    return launch(context + (binding?.let { DeferredDeleteContext.owner.asContextElement(it) } ?: EmptyCoroutineContext), start, block)
}
