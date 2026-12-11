package com.allternit.feature.delivery

import kotlinx.serialization.json.Json
import kotlinx.serialization.json.jsonObject
import org.junit.Assert.assertEquals
import org.junit.Test

class DeliveryTrackingTest {
    private fun result(status: String) = Json.parseToJsonElement("""{"structuredContent":{"stop":{"id":"dlsp_1","route_id":"dlr_9","status":"$status"},"order":{}}}""")

    @Test fun enRouteStartsSharing() =
        assertEquals(DeliveryTracking.Decision.Start("dlr_9", "dlsp_1"), DeliveryTracking.decide("delivery_stop_action", null, result("en_route")))

    @Test fun doneStopsSharing() =
        assertEquals(DeliveryTracking.Decision.Stop("dlsp_1"), DeliveryTracking.decide("delivery_stop_action", null, result("done")))

    @Test fun finishingTheRouteStopsSharing() =
        assertEquals(DeliveryTracking.Decision.Stop(null), DeliveryTracking.decide("delivery_optimize", Json.parseToJsonElement("""{"op":"finish"}""").jsonObject, Json.parseToJsonElement("{}")))

    @Test fun otherToolsDoNothing() =
        assertEquals(DeliveryTracking.Decision.None, DeliveryTracking.decide("delivery_orders", null, result("en_route")))
}
