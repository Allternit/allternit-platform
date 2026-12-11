import copy
import json
import tempfile
import unittest
from datetime import UTC, datetime, timedelta
from pathlib import Path

from fastapi.testclient import TestClient
from freight.api import create_app
from freight.cache import Cache
from freight.contracts import (SourcePolicy, PlanningRequest, Vehicle, Shipment, CargoPlacement,
                               PlannedStop, Matrix, VehicleChange, BookingAction, PulseRequest, ImportBatch, DriverEvent)
from freight.demo import seed_demo
from freight.matrix import synthetic_matrix, Valhalla
from freight.routing import build_nodes, solve_route
from freight.service import FreightService
from freight.validation import validate_load, validate_journey

NOW = datetime(2026, 12, 11, 12, tzinfo=UTC)


def stop():
    return dict(address="Synthetic stop", latitude=45, longitude=-93, window_start=NOW,
                window_end=NOW + timedelta(hours=8), service_seconds=0, original_zone="America/Chicago")


def vehicle():
    return Vehicle(id="test-van", cargo=dict(x_mm=0, y_mm=0, z_mm=0, length_mm=3700, width_mm=1780, height_mm=1900),
        obstacles=[], door_width_mm=1780, door_height_mm=1900, front_axle_x_mm=-1000, rear_axle_x_mm=2500,
        tare_front_g=1300000, tare_rear_g=1100000, front_rating_g=2200000, rear_rating_g=2600000,
        gvwr_g=4500000, payload_g=1500000, securement_verified=True, floor_rating_g_per_m2=10000000,
        equipment="cargo_van", location=stop(), driver_available_until=NOW + timedelta(hours=8),
        cost_cents_per_km=35, labor_cents_per_hour=2500, driver_max_drive_seconds=8 * 3600)


def shipment(rate=125000):
    return Shipment(pickup=stop(), delivery=stop(), rate_cents=rate, rate_status="quoted", equipment="cargo_van",
        exclusive_use=False, coloading_permitted=True, hazardous=False, special_requirements=[],
        pieces=[dict(id="piece", length_mm=600, width_mm=600, height_mm=700, mass_g=200000, orientations=["LWH"], stackable=False)])


def placement(sid="a", x=0, y=0, orientation="LWH"):
    return CargoPlacement(piece_id="piece", shipment_id=sid, stop_id=sid + "/pickup", x_mm=x, y_mm=y, z_mm=0,
                          orientation=orientation, support="floor", unload_sequence=0, instructions="Synthetic test placement")


def timed_stop(identifier, action, onboard, sid=None):
    return PlannedStop(id=identifier, shipment_id=sid, action=action, location=stop(),
                       arrival_at=NOW, departure_at=NOW, onboard_after=onboard)


class RoutingAcceptance(unittest.TestCase):
    def solve(self, shipments, request=None, v=None):
        v = v or vehicle()
        request = request or PlanningRequest(vehicle_id=v.id, start_at=NOW)
        nodes = build_nodes(v, request, shipments)
        size = len(nodes)
        matrix = Matrix(node_ids=[n[0] for n in nodes], distance_m=[[0 if i == j else 1000 for j in range(size)] for i in range(size)],
                        duration_seconds=[[0 if i == j else 60 for j in range(size)] for i in range(size)],
                        toll_cents=[[0] * size for _ in range(size)], kind="synthetic", map_version="test-only")
        result, error = solve_route(v, request, shipments, matrix)
        self.assertIsNone(error, error)
        return result

    def test_optional_shipments_are_paired_and_unprofitable_pair_is_dropped(self):
        good, bad = shipment(), shipment(1)
        result = self.solve({"good": good, "bad": bad})
        self.assertEqual(result["selected"], {"good"})
        ids = [s.id for s in result["stops"]]
        self.assertLess(ids.index("good/pickup"), ids.index("good/delivery"))
        self.assertNotIn("bad/pickup", ids)
        self.assertNotIn("bad/delivery", ids)
        self.assertEqual(sum(s.action == "pickup" for s in result["stops"]), 1)

    def test_confirmed_commitments_are_mandatory_and_onboard_is_delivery_only(self):
        v = vehicle()
        request = PlanningRequest(vehicle_id=v.id, start_at=NOW, confirmed_ids=["a"], onboard_ids=["a"])
        result = self.solve({"a": shipment(1)}, request, v)
        self.assertEqual(result["selected"], {"a"})
        self.assertNotIn("a/pickup", [s.id for s in result["stops"]])
        self.assertEqual(result["stops"][0].onboard_after, ["a"])

    def test_optional_revenue_is_counted_once_per_shipment(self):
        # Three 1 km / 60 s legs cost 105 cents mileage + 125 cents labor.
        # Counting the pair's 200-cent revenue twice would wrongly accept it.
        self.assertEqual(self.solve({"a": shipment(200)})["selected"], set())

    def test_exclusive_use_never_overlaps_another_shipment(self):
        a, b = shipment(), shipment()
        a.exclusive_use = True
        result = self.solve({"a": a, "b": b})
        self.assertEqual(result["selected"], {"a", "b"})
        self.assertTrue(all(len(leg.onboard) <= 1 for leg in result["legs"]))

    def test_capacity_is_checked_on_every_leg_with_tight_pickup_windows(self):
        v, a, b = vehicle(), shipment(), shipment()
        v.payload_g = 300000
        for s in (a, b):
            s.pickup.window_end = NOW + timedelta(minutes=5)
            s.delivery.window_start = NOW + timedelta(minutes=10)
        result = self.solve({"a": a, "b": b}, v=v)
        self.assertEqual(len(result["selected"]), 1)
        self.assertTrue(all(len(leg.onboard) * 200000 <= v.payload_g for leg in result["legs"]))

    def test_matrix_rejects_wrong_order_and_missing_vehicle_measurements(self):
        with self.assertRaises(ValueError):
            Matrix(node_ids=["a", "b"], distance_m=[[0]], duration_seconds=[[0]], toll_cents=[[0]], kind="synthetic", map_version="test")
        with self.assertRaises(ValueError):
            Valhalla("https://external.example", "map")
        with self.assertRaises(ValueError):
            Valhalla("http://127.0.0.1:8002", "map").matrix([("start", vehicle().location)], vehicle())


class PhysicalAcceptance(unittest.TestCase):
    def codes(self, v, shipments, placements, active):
        findings, axle = validate_load(v, shipments, placements, active)
        return {f.code for f in findings}, axle

    def test_valid_floor_load_and_unknown_safety_values(self):
        v = vehicle()
        codes, axle = self.codes(v, {"a": shipment()}, [placement()], ["a"])
        self.assertEqual(codes, set())
        self.assertEqual(axle["gross_g"], 2600000)
        self.assertAlmostEqual(axle["front_axle_g"] + axle["rear_axle_g"], axle["gross_g"])
        v.tare_front_g = None
        self.assertIn("unknown_vehicle", self.codes(v, {"a": shipment()}, [placement()], ["a"])[0])

    def test_wheel_well_overlap_and_impossible_orientation(self):
        v, a = vehicle(), shipment()
        v.obstacles = [dict(x_mm=0, y_mm=0, z_mm=0, length_mm=900, width_mm=230, height_mm=300)]
        # Assignment validation preserves the typed Box boundary.
        v = Vehicle.model_validate(v.model_dump())
        self.assertIn("obstacle", self.codes(v, {"a": a}, [placement()], ["a"])[0])
        self.assertIn("orientation", self.codes(vehicle(), {"a": a}, [placement(orientation="WLH")], ["a"])[0])

    def test_overloaded_rear_axle_despite_legal_gross(self):
        v, a = vehicle(), shipment()
        v.rear_rating_g = 1500000
        a.pieces[0].mass_g = 1000000
        codes, axle = self.codes(v, {"a": a}, [placement(x=3000)], ["a"])
        self.assertIn("rear_axle", codes)
        self.assertNotIn("gross", codes)
        self.assertLess(axle["gross_g"], v.gvwr_g)

    def test_blocked_door_and_inaccessible_early_delivery(self):
        v, a, b = vehicle(), shipment(), shipment()
        v.door_width_mm = 500
        stops = [timed_stop("start", "start", []), timed_stop("a/pickup", "pickup", ["a"], "a")]
        findings, _ = validate_journey(v, {"a": a}, stops, [placement()])
        self.assertIn("door_aperture", {f.code for f in findings})
        stops = [timed_stop("start", "start", ["a", "b"]), timed_stop("a/delivery", "delivery", ["b"], "a")]
        findings, _ = validate_journey(vehicle(), {"a": a, "b": b}, stops, [placement(), placement("b", x=1000)])
        self.assertIn("door_path", {f.code for f in findings})

    def test_stacking_and_moving_fixed_onboard_cargo_are_rejected(self):
        p = placement()
        p.z_mm = 700
        self.assertIn("floor_only", self.codes(vehicle(), {"a": shipment()}, [p], ["a"])[0])
        stops = [timed_stop("start", "start", ["a"])]
        findings, _ = validate_journey(vehicle(), {"a": shipment()}, stops, [placement(x=100)], [placement()])
        self.assertIn("fixed_cargo_moved", {f.code for f in findings})


class WorkflowAcceptance(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.master = tempfile.TemporaryDirectory()
        c = Cache(Path(cls.master.name) / "master.sqlite", [cls.policy()], clock=lambda: NOW)
        s = FreightService(c)
        seed_demo(s)
        result = s.optimize(PlanningRequest(vehicle_id="synthetic-van-1", start_at=NOW, maximum_alternatives=1))
        if not result["plans"]:
            raise AssertionError(result["attempts"])
        cls.valid_plan = result["plans"][0]
        cls.observations = [row["observation"] for row in c.candidates()]
        cls.vehicle_records = s.vehicles()
        c.close()

    @classmethod
    def tearDownClass(cls):
        cls.master.cleanup()

    @staticmethod
    def policy():
        return SourcePolicy(source="synthetic", methods=["fixture"], authorization_reference="test synthetic",
                            model_processing_permitted=True, export_permitted=True, polling_permitted=True, query_budget_per_hour=2)

    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.now = NOW
        self.cache = Cache(Path(self.directory.name) / "freight.sqlite", [self.policy()], clock=lambda: self.now)
        self.service = FreightService(self.cache)
        observations = copy.deepcopy(self.observations)
        for observation in observations:
            observation.pop("content_hash")
        self.cache.ingest(ImportBatch(method="fixture", completeness="complete", observations=observations))
        for record in self.vehicle_records:
            self.service.save_vehicle(VehicleChange(vehicle=record["vehicle"]))
        data = dict(self.valid_plan)
        self.plan = self.cache.state_put("plan", data["id"], data, 0, data["expires_at"])

    def tearDown(self):
        self.cache.close()
        self.directory.cleanup()

    def reviewed(self):
        return self.service.approve(self.plan["id"], 1, "Operator reviewed synthetic quote and cargo assumptions")

    def booking(self):
        plan = self.reviewed()
        return self.service.create_booking(plan["id"], next(iter(plan["source_versions"])))

    def transition(self, booking, action, result=None, key=None):
        change = BookingAction(action=action, expected_version=booking["version"], evidence="synthetic operator evidence",
                               idempotency_key=key or f"{action}-{booking['version']}", result=result)
        return self.service.booking_action(booking["id"], change), change

    def test_joint_result_has_independent_axles_and_separate_speculative_revenue(self):
        plan = self.service.get_plan(self.plan["id"])
        self.assertFalse(plan["executable"])
        self.assertEqual(plan["confirmed_revenue_cents"], 0)
        self.assertGreater(plan["speculative_revenue_cents"], 0)
        self.assertEqual(plan["profit_cents"], plan["speculative_revenue_cents"] - sum(plan["cost_breakdown_cents"].values()))
        self.assertTrue(all(leg["gross_g"] is not None for leg in plan["legs"]))
        self.assertTrue(any("Synthetic" in reason for reason in plan["execution_blockers"]))

    def test_server_default_start_does_not_become_past_between_clock_reads(self):
        import itertools
        ticks = itertools.count()
        self.cache.clock = lambda: NOW + timedelta(microseconds=next(ticks))
        result = self.service.optimize(PlanningRequest(vehicle_id="synthetic-van-1", maximum_alternatives=1))
        self.assertTrue(result["plans"], result["attempts"])

    def test_review_version_conflict_and_vehicle_change_invalidate_approval(self):
        self.reviewed()
        with self.assertRaises(ValueError):
            self.service.approve(self.plan["id"], 1, "stale double click")
        record = self.service.vehicles()[0]
        self.service.save_vehicle(VehicleChange(vehicle=record["vehicle"], expected_version=record["version"]))
        self.assertEqual(self.service.get_plan(self.plan["id"])["approval_state"], "invalidated")
        with self.assertRaises(ValueError):
            self.service.approve(self.plan["id"], 2, "cannot override an invalidated plan")

    def test_changed_quote_and_expiry_remove_derived_snapshots(self):
        self.reviewed()
        # Change an actually selected source observation.
        sid = next(iter(self.plan["source_versions"]))
        observation = next(copy.deepcopy(row["observation"]) for row in self.cache.candidates() if row["id"] == sid)
        observation.pop("content_hash")
        self.now += timedelta(seconds=1)
        observation["observed_at"] = self.now
        observation["payload"]["rate_cents"] += 100
        self.cache.ingest(ImportBatch(method="fixture", completeness="complete", observations=[observation]))
        with self.assertRaises(KeyError):
            self.service.get_plan(self.plan["id"])
        self.assertEqual(self.cache.state_list("plan"), [])

    def test_booking_double_click_and_uncertain_request_never_retries(self):
        b = self.booking()
        self.assertEqual(self.service.create_booking(b["plan_id"], b["shipment_id"])["id"], b["id"])
        for action in ("verify", "submit_for_approval", "approve", "request"):
            b, command = self.transition(b, action)
        replay = self.service.booking_action(b["id"], command)
        self.assertEqual(replay["version"], b["version"])
        b, _ = self.transition(b, "reconcile", "uncertain")
        with self.assertRaises(ValueError):
            self.transition(b, "request")
        b, _ = self.transition(b, "reconcile", "confirmed")
        self.assertEqual(b["state"], "confirmed")
        self.assertTrue(b["sandbox"])
        self.assertEqual(len(b["history"]), 6)

    def test_booking_requires_explicit_approval_and_partial_failure_invalidates_bundle(self):
        b = self.booking()
        for action in ("verify", "submit_for_approval"):
            b, _ = self.transition(b, action)
        with self.assertRaises(ValueError):
            self.transition(b, "request")
        for action in ("approve", "request"):
            b, _ = self.transition(b, action)
        b, _ = self.transition(b, "reconcile", "rejected")
        self.assertEqual(self.service.get_plan(self.plan["id"])["approval_state"], "invalidated")

    def test_manifest_export_permission_and_expiry(self):
        self.reviewed()
        manifest = self.service.manifest(self.plan["id"])
        self.assertEqual(manifest["version"], 2)
        self.assertIn("vehicle", manifest)
        self.assertTrue(manifest["pieces"])
        self.cache.policies["synthetic"].export_permitted = False
        with self.assertRaises(PermissionError):
            self.service.manifest(self.plan["id"])
        self.now += timedelta(hours=2)
        with self.assertRaises(KeyError):
            self.service.get_plan(self.plan["id"])
        self.assertEqual(self.cache.state_list("plan"), [])

    def test_offline_bundle_escapes_untrusted_manifest_text_and_keeps_export_policy(self):
        self.reviewed()
        from freight.ui import offline_html
        manifest = self.service.manifest(self.plan["id"])
        manifest["stops"][0]["location"]["address"] = '</script><script>window.untrusted=true</script>'
        bundle = offline_html(manifest)
        from html.parser import HTMLParser
        class Payload(HTMLParser):
            active = False
            text = ""
            def handle_starttag(self, tag, attrs):
                if tag == "script" and dict(attrs).get("id") == "freight-offline-manifest":
                    self.active = True
            def handle_endtag(self, tag):
                if tag == "script":
                    self.active = False
            def handle_data(self, data):
                if self.active:
                    self.text += data
        parser = Payload()
        parser.feed(bundle)
        restored = json.loads(parser.text)
        self.assertEqual(restored["stops"][0]["location"]["address"], manifest["stops"][0]["location"]["address"])
        self.assertNotIn('</script><script>window.untrusted=true</script>', bundle)
        self.cache.policies["synthetic"].export_permitted = False
        with self.assertRaises(PermissionError):
            self.service.offline_bundle(self.plan["id"])

    def test_driver_events_are_versioned_ordered_idempotent_and_persist_actuals(self):
        plan = self.reviewed()
        event = DriverEvent(plan_id=plan["id"], manifest_version=2, stop_id=plan["stop_ids"][0],
                            kind="stop_completed", parked=True, evidence="Parked operator inspection", idempotency_key="start")
        record = self.service.driver_event(plan["vehicle_id"], event)
        self.assertEqual(record["completed_stop_ids"], [plan["stop_ids"][0]])
        self.assertEqual(self.service.driver_event(plan["vehicle_id"], event)["version"], 1)
        cost = DriverEvent(plan_id=plan["id"], manifest_version=2, expected_version=1, stop_id=plan["stop_ids"][1],
                           kind="actual_cost", parked=True, cost_cents=750, evidence="Synthetic parking receipt", idempotency_key="cost")
        record = self.service.driver_event(plan["vehicle_id"], cost)
        self.assertEqual(record["actual_cost_cents"], 750)
        self.assertEqual(record["version"], 2)
        invalid = cost.model_copy(update={"manifest_version": 1, "idempotency_key": "stale"})
        with self.assertRaises(ValueError):
            self.service.driver_event(plan["vehicle_id"], invalid)
        out_of_order = event.model_copy(update={"stop_id": plan["stop_ids"][-1], "expected_version": 2, "idempotency_key": "skip"})
        with self.assertRaises(ValueError):
            self.service.driver_event(plan["vehicle_id"], out_of_order)

    def test_driver_discrepancy_blocks_plan_and_completion_needs_piece_verification(self):
        plan = self.reviewed()
        pickup = next(stop for stop in plan["stops"] if stop["action"] == "pickup")
        wrong_pieces = DriverEvent(plan_id=plan["id"], manifest_version=2, stop_id=pickup["id"],
            kind="cargo_verified", parked=True, evidence="Synthetic IDs mismatch", piece_ids=["wrong-piece"], idempotency_key="wrong")
        with self.assertRaises(ValueError):
            self.service.driver_event(plan["vehicle_id"], wrong_pieces)
        discrepancy = DriverEvent(plan_id=plan["id"], manifest_version=2, stop_id=pickup["id"],
            kind="discrepancy", parked=True, evidence="Measured width differs from manifest", idempotency_key="discrepancy")
        record = self.service.driver_event(plan["vehicle_id"], discrepancy)
        self.assertEqual(record["history"][0]["evidence"], "Measured width differs from manifest")
        self.assertEqual(self.service.get_plan(plan["id"])["approval_state"], "invalidated")

    def pulse(self, state="EMPTY_SEEKING", trigger="timer", error="none"):
        return PulseRequest(intent=dict(source="synthetic", region="MN", equipment="cargo_van", horizon_end=NOW + timedelta(hours=2),
            vehicle_ids=["synthetic-van-1"], priority=1, deadline=NOW + timedelta(hours=1), permission_profile="synthetic",
            dedupe_key="test"), vehicle_state=state, trigger=trigger, source_error=error)

    def test_pulse_off_duty_coalescing_rate_ceiling_and_policy_denial(self):
        from freight.pulse import decide
        self.assertEqual(decide(self.service, self.pulse(state="OFF_DUTY"))["status"], "off_duty")
        self.assertEqual(decide(self.service, self.pulse())["status"], "dry_run_ready")
        self.assertEqual(decide(self.service, self.pulse())["status"], "coalesced")
        self.now += timedelta(minutes=4)
        self.assertEqual(decide(self.service, self.pulse())["status"], "dry_run_ready")
        self.now += timedelta(minutes=4)
        self.assertEqual(decide(self.service, self.pulse())["status"], "quota_denied")
        self.cache.policies["synthetic"].polling_permitted = False
        self.assertEqual(decide(self.service, self.pulse())["status"], "polling_denied")
        self.assertTrue(all(p["queries_executed"] == 0 for p in self.cache.state_list("pulse")))

    def test_pulse_auth_challenge_stays_paused_and_transient_error_backs_off(self):
        from freight.pulse import decide
        result = decide(self.service, self.pulse(error="transient"))
        self.assertEqual(result["status"], "backoff")
        second = decide(self.service, self.pulse(error="transient"))
        self.assertGreater(second["next_due_at"], result["next_due_at"])
        self.assertEqual(decide(self.service, self.pulse(error="auth_challenge"))["status"], "human_intervention_required")
        self.assertEqual(decide(self.service, self.pulse())["status"], "human_intervention_required")
        reviewed = self.pulse().model_copy(update={"resume_after_review": True, "review_evidence": "Operator reauthorized the synthetic source"})
        self.assertEqual(decide(self.service, reviewed)["status"], "dry_run_ready")

    def test_packing_failure_reduces_the_candidate_bundle_instead_of_repeating_it(self):
        rows = []
        for row in self.cache.candidates()[:2]:
            observation = copy.deepcopy(row["observation"])
            observation.pop("content_hash")
            observation["observed_at"] = NOW + timedelta(seconds=1)
            observation["payload"] = shipment().model_dump(mode="json")
            observation["payload"]["pieces"][0].update(length_mm=2500, width_mm=1300, height_mm=700)
            rows.append(observation)
        self.now += timedelta(seconds=1)
        self.cache.ingest(ImportBatch(method="fixture", completeness="complete", observations=rows))
        candidates = [row["id"] for row in self.cache.candidates() if row["observation"]["external_id"] in {o["external_id"] for o in rows}]
        result = self.service.optimize(PlanningRequest(vehicle_id="synthetic-van-1", candidate_ids=candidates,
                                                       start_at=self.now, maximum_alternatives=1))
        self.assertTrue(result["plans"], result["attempts"])
        self.assertEqual(len(result["plans"][0]["source_versions"]), 1)
        self.assertTrue(any(attempt["status"] == "packing_unresolved" for attempt in result["attempts"]))

    def test_rest_operator_flow_is_authenticated_and_cross_origin_is_denied(self):
        token = "test-" + "x" * 40
        with TestClient(create_app(self.cache, token, self.service)) as client:
            headers = {"Authorization": "Bearer " + token}
            self.assertEqual(client.get("/v1/freight/workspace").status_code, 401)
            self.assertEqual(client.get("/v1/freight/workspace", headers={**headers, "Origin": "https://untrusted.example"}).status_code, 403)
            response = client.post(f"/v1/freight/plans/{self.plan['id']}/approve", headers=headers,
                                   json=dict(expected_version=1, evidence="operator reviewed synthetic data"))
            self.assertEqual(response.status_code, 200, response.text)
            self.assertEqual(response.json()["approval_state"], "approved")
            self.assertEqual(client.get(f"/v1/freight/plans/{self.plan['id']}/manifest", headers=headers).status_code, 200)
            self.assertEqual(client.post("/mcp/", json={}).status_code, 401)
            self.assertEqual(client.get("/v1/freight/workspace", headers=headers).headers["Cache-Control"], "no-store")
