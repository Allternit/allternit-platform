"""Application operations shared by HTTP, MCP and the responsive operator app."""
import threading
import uuid
from functools import wraps
from datetime import timedelta

from .cache import digest
from .contracts import Vehicle, VehicleChange, PlanningRequest, JourneyPlan, BookingAction
from .optimizer import optimize


def serialized(function):
    @wraps(function)
    def call(self, *args, **kwargs):
        with self._operations:
            return function(self, *args, **kwargs)
    return call


class FreightService:
    def __init__(self, cache, road_provider=None, dat=None):
        self.cache = cache
        self.road_provider = road_provider
        self.dat = dat
        self._planning = threading.Lock()
        self._operations = threading.RLock()

    def status(self):
        from importlib.util import find_spec
        return dict(phase="planning-sandbox", live_adapters=bool(self.dat), booking=False,
                    dat=self.dat.status() if self.dat else {"configured": bool(self.cache.policies.get("dat_one")), "state": "phone_capture_only",
                        "message": "Use the updated Allternit iPhone app to sign in and capture visible DAT results. This server has no desktop DAT browser."},
                    booking_sandbox=True, executable_plans=False, pulse="dry-run",
                    optimizer_available=find_spec("ortools") is not None and find_spec("packingsolver") is not None,
                    road_routing_configured=self.road_provider is not None)

    def vehicles(self):
        return self.cache.state_list("vehicle")

    @serialized
    def dat_snapshot(self, snapshot):
        from .dat import ingest_snapshot
        return ingest_snapshot(self.cache, snapshot)

    def workspace(self, *, for_model=False):
        return dict(status=self.status(), vehicles=self.vehicles(), candidates=self.cache.candidates(for_model=for_model),
                    plans=self.plans(for_model=for_model), bookings=self.bookings(for_model=for_model),
                    pulse=[p for p in self.cache.state_list("pulse") if self._visible(p, for_model)],
                    driver=[p for p in self.cache.state_list("driver") if self._visible(p, for_model)],
                    server_time=self.cache.clock().isoformat())

    @serialized
    def driver_event(self, vehicle_id, event):
        plan = self.get_plan(event.plan_id)
        if plan["vehicle_id"] != vehicle_id or plan["approval_state"] != "approved" or plan["version"] != event.manifest_version:
            raise ValueError("driver action requires the current reviewed vehicle manifest")
        if event.stop_id not in plan["stop_ids"]:
            raise ValueError("stop is not part of this manifest")
        identifier = "driver-" + plan["id"]
        record = self.cache.state_get("driver", identifier)
        fingerprint = digest(event.model_dump(mode="json"))
        for entry in (record or {}).get("history", []):
            if entry["idempotency_key"] == event.idempotency_key:
                if entry["fingerprint"] != fingerprint:
                    raise ValueError("idempotency key was reused for another driver action")
                return record
        completed = list((record or {}).get("completed_stop_ids", []))
        if event.kind == "stop_completed":
            if len(completed) >= len(plan["stop_ids"]) or plan["stop_ids"][len(completed)] != event.stop_id:
                raise ValueError("complete the current next task before advancing the manifest")
            stop = next(s for s in plan["stops"] if s["id"] == event.stop_id)
            if stop["action"] in ("pickup", "delivery") and not any(
                    entry["kind"] == "cargo_verified" and entry["stop_id"] == event.stop_id for entry in (record or {}).get("history", [])):
                raise ValueError("verify this stop's cargo before marking its task complete")
            completed.append(event.stop_id)
        required = {"actual_cost": "cost_cents", "actual_distance": "distance_m", "wait_time": "wait_seconds",
                    "document_captured": "document_sha256"}
        if event.kind in required and getattr(event, required[event.kind]) is None:
            raise ValueError("driver event is missing its measured value or document fingerprint")
        if event.kind == "cargo_verified":
            stop = next(s for s in plan["stops"] if s["id"] == event.stop_id)
            expected = {p["piece_id"] for p in plan["placements"] if p["shipment_id"] == stop["shipment_id"]}
            if set(event.piece_ids) != expected or len(event.piece_ids) != len(expected):
                raise ValueError("verified piece IDs differ from this stop's manifest")
        entry = dict(event.model_dump(mode="json"), fingerprint=fingerprint, at=self.cache.clock().isoformat())
        history = (record or {}).get("history", []) + [entry]
        data = dict(plan_id=plan["id"], vehicle_id=vehicle_id, manifest_version=plan["version"], sandbox=True,
                    source_names=plan["source_names"], completed_stop_ids=completed, history=history,
                    actual_cost_cents=sum(e.get("cost_cents") or 0 for e in history),
                    actual_distance_m=sum(e.get("distance_m") or 0 for e in history),
                    actual_wait_seconds=sum(e.get("wait_seconds") or 0 for e in history))
        result = self.cache.state_put("driver", identifier, data, event.expected_version, plan["expires_at"], "driver." + event.kind)
        if event.kind == "discrepancy":
            invalidated = dict(plan, approval_state="invalidated", execution_blockers=plan["execution_blockers"] +
                               ["Driver reported a discrepancy; stop and obtain a reviewed replan"])
            self.cache.state_put("plan", plan["id"], invalidated, plan["version"], plan["expires_at"], "plan.invalidated")
        return result

    @serialized
    def save_vehicle(self, change: VehicleChange):
        value = self.cache.state_put("vehicle", change.vehicle.id, dict(vehicle=change.vehicle.model_dump(mode="json")),
                                    change.expected_version, event="vehicle.state_changed")
        # Vehicle changes never rewrite a journey silently. Readers invalidate the
        # snapshot when its recorded vehicle version differs.
        return value

    def _visible(self, record, for_model):
        names = record.get("source_names", [])
        return all(source in self.cache.policies and
                   (not for_model or self.cache.policies[source].model_processing_permitted) for source in names)

    def get_plan(self, identifier, *, for_model=False):
        plan = self.cache.state_get("plan", identifier)
        if not plan or not self._visible(plan, for_model):
            raise KeyError("plan not found, expired or access denied")
        current = {row["id"]: row["observation"]["content_hash"] for row in self.cache.candidates(for_model=for_model)}
        vehicle = self.cache.state_get("vehicle", plan["vehicle_id"])
        invalid = any(current.get(sid) != content_hash for sid, content_hash in plan["source_versions"].items())
        invalid = invalid or not vehicle or vehicle["version"] != plan["vehicle_version"]
        if invalid:
            plan = dict(plan, approval_state="invalidated", executable=False,
                        execution_blockers=plan["execution_blockers"] + ["Source freight or vehicle changed; replan and review"])
        return plan

    def plans(self, *, for_model=False):
        output = []
        for record in self.cache.state_list("plan"):
            try:
                output.append(self.get_plan(record["id"], for_model=for_model))
            except KeyError:
                pass
        return output

    def optimize(self, request: PlanningRequest, *, for_model=False):
        if not self.status()["optimizer_available"]:
            raise ValueError("local route/cargo solver packages are unavailable in this instance")
        planning_now = self.cache.clock()
        if request.start_at is None:
            request = request.model_copy(update={"start_at": planning_now})
        if not self._planning.acquire(blocking=False):
            raise ValueError("another optimization is running; retry after it completes")
        try:
            record = self.cache.state_get("vehicle", request.vehicle_id)
            if not record:
                raise ValueError("vehicle is not registered")
            rows = self.cache.candidates(for_model=for_model)
            provider = self.road_provider.matrix if request.matrix_kind == "valhalla" and self.road_provider else None
            result = optimize(Vehicle.model_validate(record["vehicle"]), request, rows, provider, lambda: planning_now)
            output = []
            for plan in result["plans"]:
                data = dict(plan.model_dump(mode="json"), vehicle_version=record["version"])
                value = self.cache.state_put("plan", plan.id, data, 0, plan.expires_at.isoformat(), "plan.validated")
                output.append(self.get_plan(value["id"], for_model=for_model))
            return dict(result, plans=output)
        finally:
            self._planning.release()

    @serialized
    def approve(self, identifier, expected_version, evidence):
        plan = self.get_plan(identifier)
        if plan["approval_state"] == "invalidated":
            raise ValueError("plan was invalidated; replan before approval")
        if not evidence.strip():
            raise ValueError("operator approval evidence is required")
        # Review acceptance is not executable authorization or booking confirmation.
        data = dict(plan, approval_state="approved", review_evidence=evidence,
                    reviewed_at=self.cache.clock().isoformat())
        return self.cache.state_put("plan", identifier, data, expected_version, plan["expires_at"], "plan.reviewed")

    @serialized
    def create_booking(self, plan_id, shipment_id):
        plan = self.get_plan(plan_id)
        if plan["approval_state"] != "approved":
            raise ValueError("review this plan before opening a booking simulator")
        if shipment_id not in plan["source_versions"]:
            raise ValueError("shipment does not belong to this plan")
        identifier = "sandbox-" + digest([plan_id, shipment_id])[:32]
        previous = self.cache.state_get("booking", identifier)
        if previous:
            return previous
        if any(record["shipment_id"] == shipment_id and record["state"] not in ("rejected", "cancelled")
               for record in self.cache.state_list("booking")):
            raise ValueError("shipment already has an active sandbox reservation; reconcile it before another request")
        data = dict(plan_id=plan_id, plan_version=plan["version"], shipment_id=shipment_id,
                    source_names=plan["source_names"], state="candidate", approval=False,
                    sandbox=True, history=[], expires_at=plan["expires_at"])
        try:
            return self.cache.state_put("booking", identifier, data, 0, plan["expires_at"], "booking.sandbox_created")
        except ValueError:
            previous = self.cache.state_get("booking", identifier)
            if previous:
                return previous
            raise

    def bookings(self, *, for_model=False):
        return [record for record in self.cache.state_list("booking") if self._visible(record, for_model)]

    @serialized
    def booking_action(self, identifier, action: BookingAction):
        record = self.cache.state_get("booking", identifier)
        if not record or not self._visible(record, False):
            raise KeyError("booking simulator not found or expired")
        fingerprint = digest(action.model_dump(mode="json"))
        for event in record["history"]:
            if event["idempotency_key"] == action.idempotency_key:
                if event["fingerprint"] != fingerprint:
                    raise ValueError("idempotency key was reused for a different action")
                return record
        state = record["state"]
        if action.action != "cancel":
            plan = self.get_plan(record["plan_id"])
            if plan["approval_state"] != "approved" or plan["version"] != record["plan_version"]:
                raise ValueError("journey changed; review/replan before continuing the booking simulator")
        transitions = {("candidate", "verify"): "verified", ("verified", "submit_for_approval"): "approval_pending",
                       ("approval_pending", "approve"): "approval_pending", ("approval_pending", "request"): "requested"}
        if action.action == "cancel":
            if state in ("confirmed", "uncertain", "requested") and not action.evidence.strip():
                raise ValueError("cancellation/reconciliation evidence is required")
            new_state = "cancelled"
        elif action.action == "reconcile" and state in ("requested", "uncertain") and action.result:
            new_state = action.result
        elif (state, action.action) in transitions:
            if action.action == "request" and not record["approval"]:
                raise ValueError("explicit operator approval is required")
            new_state = transitions[(state, action.action)]
        else:
            raise ValueError("invalid transition; uncertain requests require reconciliation, never automatic retry")
        event = dict(action=action.action, from_state=state, to_state=new_state, evidence=action.evidence,
                     at=self.cache.clock().isoformat(), idempotency_key=action.idempotency_key, fingerprint=fingerprint)
        data = dict(record, state=new_state, approval=record["approval"] or action.action == "approve",
                    history=record["history"] + [event])
        try:
            saved = self.cache.state_put("booking", identifier, data, action.expected_version,
                                        record["expires_at"], "booking.sandbox_" + new_state)
            if new_state in ("rejected", "cancelled"):
                plan = self.cache.state_get("plan", record["plan_id"])
                if plan and plan["approval_state"] != "invalidated":
                    invalidated = dict(plan, approval_state="invalidated", execution_blockers=plan["execution_blockers"] +
                                       ["A sandbox booking failed or was cancelled; replan the remaining bundle"])
                    self.cache.state_put("plan", plan["id"], invalidated, plan["version"], plan["expires_at"], "plan.invalidated")
            return saved
        except ValueError:
            current = self.cache.state_get("booking", identifier)
            if current and any(e["fingerprint"] == fingerprint for e in current["history"]):
                return current
            raise

    def manifest(self, plan_id, *, for_model=False):
        plan = self.get_plan(plan_id, for_model=for_model)
        if plan["approval_state"] != "approved":
            raise ValueError("manifest requires a reviewed current plan")
        sources = [self.cache.policies[name] for name in plan["source_names"]]
        if not all(policy.export_permitted for policy in sources):
            raise PermissionError("one or more sources forbid offline/exported manifests")
        vehicle = self.cache.state_get("vehicle", plan["vehicle_id"])
        candidates = {row["id"]: row for row in self.cache.candidates()}
        pieces = {sid: candidates[sid]["observation"]["payload"]["pieces"] for sid in plan["source_versions"]}
        return dict(schema_version=1, sandbox=True, executable=False, plan_id=plan_id, version=plan["version"],
                    expires_at=plan["expires_at"], vehicle_id=plan["vehicle_id"],
                    vehicle=vehicle["vehicle"], pieces=pieces,
                    stops=plan["stops"], placements=plan["placements"],
                    restrictions=plan["execution_blockers"], source_names=plan["source_names"])

    def offline_bundle(self, plan_id):
        from .ui import offline_html
        manifest = self.manifest(plan_id)
        return dict(filename=f"freight-driver-{manifest['version']}.html", mime_type="text/html",
                    html=offline_html(manifest), expires_at=manifest["expires_at"])
