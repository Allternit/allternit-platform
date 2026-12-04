package com.allternit.feature.chat.runtimes

/*
 * Runtime screen entry (Runtime views everywhere, contract A; iOS RuntimeScreens.entries is the reference).
 * Derived on the phone from the registry list, no new route: a runtime with a look of its own is an entry in
 * Apps, shown under Discover and, when installed, under Installed.
 */
data class RuntimeScreenEntry(
    val runtimeId: String,
    val name: String,
    val vendor: String,
    /** "terminal" then "desktop", the ones the runtime has. */
    val looks: List<String>,
    val defaultLook: String,
    val liveApp: Boolean,
    /** On this computer (the host reports it) or a bot of the user runs on it. */
    val installed: Boolean,
) {
    val id: String get() = "runtime:$runtimeId"
    val looksLabel: String get() = looks.joinToString(" · ") { if (it == "desktop") "Desktop" else "Terminal" }
}

/** The looks a runtime has, in order: terminal then desktop. */
fun lookNamesOf(runtime: RuntimeEntry?): List<String> =
    listOfNotNull("terminal".takeIf { runtime?.terminal != null }, "desktop".takeIf { runtime?.desktop != null })

/**
 * The contract rule: skip a runtime with no look; looks terminal then desktop; default look is the runtime's when it
 * has it; installed when [installedIds] holds it or a bot uses it ([botRuntimeIds]).
 */
fun runtimeScreenEntries(runtimes: List<RuntimeEntry>, installedIds: Set<String>, botRuntimeIds: Set<String>): List<RuntimeScreenEntry> =
    runtimes.mapNotNull { r ->
        val looks = lookNamesOf(r)
        if (looks.isEmpty()) return@mapNotNull null
        RuntimeScreenEntry(
            runtimeId = r.id, name = r.name, vendor = r.vendor, looks = looks,
            defaultLook = if (r.lookDefault in looks) r.lookDefault else looks.first(),
            liveApp = r.liveUi != null,
            installed = r.id in installedIds || r.id in botRuntimeIds,
        )
    }
