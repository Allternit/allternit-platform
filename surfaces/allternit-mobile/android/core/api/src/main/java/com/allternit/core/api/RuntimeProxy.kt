package com.allternit.core.api

import okhttp3.HttpUrl

/**
 * cloud-api's runtime relay endpoint (iOS RuntimeRelayClient): `POST {cloud}/api/v1/runtime-devices/:id/proxy`
 * carries a `{ method, path, headers, body }` envelope to the user's computer. Lives in :core:api so any
 * feature (chat, artifacts Pages) builds the same URL.
 */
object RuntimeProxy {
    fun url(config: ApiConfig, runtimeId: String): HttpUrl = config.cloudBaseUrl.newBuilder()
        .addPathSegments("api/v1/runtime-devices")
        .addPathSegment(runtimeId)
        .addPathSegment("proxy")
        .build()
}
