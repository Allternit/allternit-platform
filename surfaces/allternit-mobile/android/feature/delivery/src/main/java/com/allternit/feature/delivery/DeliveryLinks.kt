package com.allternit.feature.delivery

/** Navigation only. A draft link never creates/books/approves anything. Membership is still checked by the server. */
data class DeliveryOpenTarget(val intake: String?, val workspace: String?)
object DeliveryLinks {
    /** Browser handoff contains only crew navigation IDs, never public status capabilities. */
    fun appUrl(workspace: String, order: String?): String? {
        if (!Regex("dlw_[A-Za-z0-9_-]{1,124}").matches(workspace)) return null
        if (order != null && !Regex("dlo_[A-Za-z0-9_-]{1,124}").matches(order)) return null
        return "https://ai.allternit.com/app/vendor/delivery?workspace=$workspace" +
            (order?.let { "&order=$it" } ?: "")
    }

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
        val intake = query["intake"] ?: query["order"] ?: old
        val workspace = query["workspace"]
        if (intake != null && !Regex("dlo_[A-Za-z0-9_-]{1,124}").matches(intake)) return null
        if (workspace != null && !Regex("dlw_[A-Za-z0-9_-]{1,124}").matches(workspace)) return null
        DeliveryOpenTarget(intake, workspace)
    }.getOrNull()
}
