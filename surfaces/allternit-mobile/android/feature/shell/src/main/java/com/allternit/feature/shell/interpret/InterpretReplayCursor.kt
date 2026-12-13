package com.allternit.feature.shell.interpret

/** Initial ephemeral snapshot confirms the socket, never acknowledges unseen durable history. */
internal class InterpretReplayCursor(afterSeq: Long) {
    enum class Decision { SNAPSHOT, EVENT, IGNORE }
    var lastSeq = afterSeq; private set
    private var confirmed = false
    init { require(afterSeq >= 0) }
    fun accept(type: String, seq: Long): Decision {
        require(seq >= 0)
        if (!confirmed) {
            check(type == "session.updated") { "Expected authenticated session snapshot" }
            confirmed = true
            return Decision.SNAPSHOT
        }
        if (seq <= lastSeq) return Decision.IGNORE
        lastSeq = seq
        return Decision.EVENT
    }
}
