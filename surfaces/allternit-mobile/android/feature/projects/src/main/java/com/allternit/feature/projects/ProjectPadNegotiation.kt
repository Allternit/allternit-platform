package com.allternit.feature.projects

import kotlinx.serialization.json.*

/** Only the exact full legacy wire echo may stand in for this device's local Al preference. */
internal object ProjectPadNegotiation {
    fun merge(local: JsonObject?, remote: JsonObject, supportsAl: Boolean): JsonObject {
        val localAl = (local?.get("view") as? JsonPrimitive)?.content == "al"
        val echo = local?.let { wire(it, supportsAl = false) }
        return if (!supportsAl && localAl && remote == echo) JsonObject(remote + ("view" to JsonPrimitive("al"))) else remote
    }
    fun wire(pad: JsonObject, supportsAl: Boolean): JsonObject =
        if (!supportsAl && (pad["view"] as? JsonPrimitive)?.content == "al") JsonObject(pad + ("view" to JsonPrimitive("pad"))) else pad
}
