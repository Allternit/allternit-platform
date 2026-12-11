package com.allternit.feature.delivery

/** Navigation only. A draft link never creates/books/approves anything. Membership is still checked by the server. */
data class DeliveryOpenTarget(val intake: String?, val workspace: String?)
object DeliveryLinks {
    fun parse(raw: String): DeliveryOpenTarget? = runCatching {
        val uri = java.net.URI(raw)
        val native = uri.scheme == "allternit" && uri.host == "delivery"
        val web = uri.scheme == "https" && uri.host in setOf("ai.allternit.com", "m.allternit.com") &&
            (uri.path == "/app/vendor/delivery" || uri.path == "/delivery" || uri.path.startsWith("/delivery/"))
        if (!native && !web) return null
        val query = uri.rawQuery.orEmpty().split('&').mapNotNull {
            val pair = it.split('=', limit = 2)
            if (pair.size != 2) null else java.net.URLDecoder.decode(pair[0], "UTF-8") to java.net.URLDecoder.decode(pair[1], "UTF-8")
        }.toMap()
        val path = uri.path.orEmpty().split('/').filter(String::isNotEmpty)
        val old = if (native && path.size == 2 && path[0] == "order") path[1] else if (web && path.size == 3 && path[1] == "order") path[2] else null
        val id = Regex("[A-Za-z0-9_-]{1,128}")
        val intake = (query["intake"] ?: query["order"] ?: old)?.takeIf { id.matches(it) }
        val workspace = query["workspace"]?.takeIf { id.matches(it) }
        DeliveryOpenTarget(intake, workspace)
    }.getOrNull()
}
