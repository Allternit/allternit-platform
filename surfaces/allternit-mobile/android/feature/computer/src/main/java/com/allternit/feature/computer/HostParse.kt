package com.allternit.feature.computer

/**
 * Quick connect / Add a computer: `user@host:port` parsing (Shell IA 12-04, step A6).
 *
 * Contract (CONTRACT.md "2026-12-04 Shell IA", HOST PARSE): `^(?:([^@\s]+)@)?(\[[^\]]+\]|[^:@\s]+)(?::(\d+))?$`,
 * user defaults to root, port to 22, port must be 1-65535. Same rule and vectors as web
 * `src/components/computers/add/parse-host.ts` (W7), iOS `HostParse.swift` and `ShellIA.parseHost` in
 * feature:shell (which this module cannot depend on).
 */
internal object HostParse {
    data class Parsed(val user: String, val host: String, val port: Int)

    const val DEFAULT_USER = "root"
    const val DEFAULT_PORT = 22

    private val regex = Regex("""^(?:([^@\s]+)@)?(\[[^\]]+\]|[^:@\s]+)(?::(\d+))?$""")

    /** Null when [input] is not a host. A bracketed IPv6 keeps its brackets (`[fe80::1]`). */
    fun parse(input: String): Parsed? {
        val m = regex.matchEntire(input.trim()) ?: return null
        val port = m.groups[3]?.value?.let { it.toIntOrNull() ?: return null } ?: DEFAULT_PORT
        if (port < 1 || port > 65535) return null
        return Parsed(m.groups[1]?.value ?: DEFAULT_USER, m.groups[2]!!.value, port)
    }

    /** The six contract vectors (shared with web and iOS). */
    val VECTORS: List<Pair<String, Parsed?>> = listOf(
        "example.com" to Parsed("root", "example.com", 22),
        "eoj@10.0.0.5" to Parsed("eoj", "10.0.0.5", 22),
        "build.local:2222" to Parsed("root", "build.local", 2222),
        "deploy@box.example.com:2200" to Parsed("deploy", "box.example.com", 2200),
        "ops@[fe80::1]:2222" to Parsed("ops", "[fe80::1]", 2222),
        "not a host" to null,
        "eoj@" to null,
    )

    /** The host as the runtime dials it: brackets off an IPv6 literal (the socket resolver does not take `[...]`). */
    fun hostForApi(host: String): String = if (host.startsWith("[") && host.endsWith("]")) host.substring(1, host.length - 1) else host

    /** Text for the field from parts (found on the network, ~/.ssh/config). Leaves out the defaults. */
    fun format(user: String?, host: String, port: Int?): String {
        val h = if (host.contains(':') && !host.startsWith("[")) "[$host]" else host
        val u = if (!user.isNullOrEmpty()) "$user@" else ""
        val p = if (port != null && port != DEFAULT_PORT) ":$port" else ""
        return "$u$h$p"
    }
}
