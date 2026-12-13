package com.allternit.feature.shell.interpret

/** Producer target and headphone recipient are distinct from this device's outgoing target. */
internal data class InterpretDirection(val ownTrack: String, val source: String, val target: String, val twoPerson: Boolean) {
    fun receives(producerTrack: String, producerTarget: String, epoch: Int, currentEpoch: Int): Boolean =
        epoch == currentEpoch && producerTarget == (if (twoPerson) source else target) &&
            (if (twoPerson) producerTrack != ownTrack else producerTrack == ownTrack)
}
