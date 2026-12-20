"""Self-contained synthetic round trip; no network or real provider records."""
from datetime import timedelta

from .contracts import ImportBatch, SourcePolicy, Vehicle, VehicleChange


def seed_demo(service):
    cache = service.cache
    policy = cache.policies.get("synthetic")
    if not policy or "fixture" not in policy.methods:
        raise PermissionError("the synthetic fixture source must be explicitly configured")
    now = cache.clock()
    locations = [("Minneapolis, MN", 44.98, -93.27), ("Eau Claire, WI", 44.81, -91.50),
                 ("Madison, WI", 43.07, -89.40), ("Chicago, IL", 41.88, -87.63)]
    def stop(index, hour=0):
        city, lat, lon = locations[index]
        return dict(address=city, latitude=lat, longitude=lon, window_start=now.isoformat(),
                    window_end=(now + timedelta(hours=36)).isoformat(), original_zone="America/Chicago", service_seconds=600)
    observations = []
    cases = [(0, 2, 130000, "Partial outbound"), (2, 3, 65000, "Madison connection"),
             (3, 0, 150000, "Speculative return"), (0, 1, 500, "Low margin detour")]
    for i, (origin, destination, rate, label) in enumerate(cases):
        observations.append(dict(source="synthetic", external_id="journey-" + str(i), observed_at=now.isoformat(),
            permitted_expiry=(now + timedelta(hours=1)).isoformat(), reference="fixture:" + label,
            query_scope="synthetic:MN-WI-IL", availability="available", payload=dict(pickup=stop(origin), delivery=stop(destination),
                rate_cents=rate, rate_status="quoted", broker="Synthetic broker", equipment="cargo_van", exclusive_use=False,
                coloading_permitted=True, hazardous=False, special_requirements=[], last_verified=now.isoformat(),
                pieces=[dict(id="pallet-" + str(i), length_mm=800, width_mm=600, height_mm=700, mass_g=150000,
                             orientations=["LWH", "WLH"], stackable=False)])))
    counts = cache.ingest(ImportBatch(method="fixture", completeness="complete", observations=observations))
    for i in range(2):
        identifier = "synthetic-van-" + str(i + 1)
        existing = cache.state_get("vehicle", identifier)
        vehicle = Vehicle(id=identifier, cargo=dict(x_mm=0, y_mm=0, z_mm=0, length_mm=3700, width_mm=1780, height_mm=1900),
            obstacles=[], door_width_mm=1780, door_height_mm=1800, front_axle_x_mm=-1000, rear_axle_x_mm=2500,
            tare_front_g=1300000, tare_rear_g=1100000, front_rating_g=2200000, rear_rating_g=2600000,
            gvwr_g=4500000, payload_g=1500000, securement_verified=True, floor_rating_g_per_m2=1000000,
            equipment="cargo_van", location=stop(0), driver_available_until=now + timedelta(hours=36),
            cost_cents_per_km=35, labor_cents_per_hour=2500, driver_max_drive_seconds=28 * 3600,
            restrictions_verified=False)
        service.save_vehicle(VehicleChange(vehicle=vehicle, expected_version=existing["version"] if existing else 0))
    return counts
