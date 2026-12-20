"""Bounded route/packing loop. Only independent-validator-passing arrangements survive."""
import math
import uuid
from datetime import datetime, UTC, timedelta

from .contracts import Shipment, JourneyPlan
from .matrix import synthetic_matrix
from .packing import pack_route
from .routing import build_nodes, solve_route
from .validation import validate_journey


def economics(vehicle, request, shipments, route):
    selected = route["selected"]
    confirmed = sum(shipments[s].rate_cents for s in selected if s in request.confirmed_ids and shipments[s].rate_status == "confirmed")
    speculative = sum(shipments[s].rate_cents for s in selected if s not in request.confirmed_ids or shipments[s].rate_status != "confirmed")
    distance = sum(leg.distance_m for leg in route["legs"])
    duration = round((route["stops"][-1].arrival_at - request.start_at).total_seconds())
    revenue = confirmed + speculative
    costs = dict(mileage=math.ceil(distance * vehicle.cost_cents_per_km / 1000),
                 labor=math.ceil(duration * vehicle.labor_cents_per_hour / 3600),
                 tolls=route["toll_cents"], handling=len(selected) * request.costs.handling_per_shipment_cents,
                 factoring=math.ceil(revenue * request.costs.factoring_basis_points / 10000),
                 quoted_risk=sum(request.costs.quoted_risk_cents for s in selected if shipments[s].rate_status != "confirmed"),
                 fixed=request.costs.fixed_journey_cents)
    return confirmed, speculative, distance, duration, costs, revenue - sum(costs.values())


def optimize(vehicle, request, candidates, matrix_provider=None, clock=None):
    now = (clock or (lambda: datetime.now(UTC)))()
    rows = {row["id"]: row for row in candidates}
    wanted = set(request.candidate_ids or rows) | set(request.confirmed_ids)
    missing = set(request.confirmed_ids) - rows.keys()
    if missing:
        raise ValueError("a confirmed commitment is missing, expired, denied or unavailable")
    if request.start_at < now:
        raise ValueError("planning start must not precede the current clock")
    shipments, rejected = {}, []
    for sid in sorted(wanted):
        row = rows.get(sid)
        reason = None
        if not row:
            reason = "candidate is missing, expired or unavailable"
        else:
            shipment = Shipment.model_validate(row["observation"]["payload"])
            if row["freshness"] not in ("recent", "unconfirmed") or row["observation"]["availability"] != "available":
                reason = "availability needs fresh verification"
            elif shipment.equipment != vehicle.equipment or not vehicle.equipment:
                reason = "equipment does not match"
            elif shipment.rate_cents is None or shipment.rate_status == "unknown":
                reason = "rate is unknown"
            elif shipment.exclusive_use is None or shipment.coloading_permitted is None:
                reason = "exclusive-use or co-loading terms are unknown"
            elif shipment.hazardous is not False or shipment.special_requirements != []:
                reason = "special requirements are unknown or unsupported by this pilot"
            elif not shipment.pieces or any(any(getattr(p, k) is None for k in ("length_mm", "width_mm", "height_mm", "mass_g", "orientations")) for p in shipment.pieces):
                reason = "piece geometry, mass or orientation is unknown"
            else:
                stops = [shipment.delivery] + ([] if sid in request.onboard_ids else [shipment.pickup])
                if any(s.window_start is None or s.window_end is None or s.service_seconds is None or
                       s.latitude is None or s.longitude is None for s in stops):
                    reason = "stop coordinates, windows or service times are unknown"
                elif any(s.window_end < request.start_at or s.window_start > request.start_at + timedelta(seconds=request.horizon_seconds) for s in stops):
                    reason = "stop window is outside the planning horizon"
        if reason:
            if sid in request.confirmed_ids:
                raise ValueError("confirmed commitment cannot be planned: " + reason)
            rejected.append(dict(id=sid, reason=reason))
        else:
            shipments[sid] = shipment
    if len(shipments) > 30:
        ranked = sorted(shipments, key=lambda sid: (sid not in request.confirmed_ids, -shipments[sid].rate_cents, sid))
        for sid in ranked[30:]:
            rejected.append(dict(id=sid, reason="outside the bounded 30-shipment route shortlist"))
            del shipments[sid]
    if not shipments:
        return dict(plans=[], excluded=rejected, attempts=[], status="no_eligible_candidates")
    fixed_keys = {(p.shipment_id, p.piece_id) for p in request.fixed_placements}
    expected_fixed = {(sid, p.id) for sid in request.onboard_ids for p in shipments[sid].pieces}
    if fixed_keys != expected_fixed or len(fixed_keys) != len(request.fixed_placements):
        raise ValueError("each onboard piece requires one fixed placement; future cargo cannot be marked onboard")
    nodes = [(n[0], n[1]) for n in build_nodes(vehicle, request, shipments)]
    if request.matrix_kind == "valhalla" and matrix_provider is None:
        raise ValueError("local Valhalla is not configured; synthetic routing was not substituted")
    matrix = matrix_provider(nodes, vehicle) if matrix_provider else synthetic_matrix(nodes)
    if matrix.kind != request.matrix_kind:
        raise ValueError("matrix provider returned a different routing mode")
    plans, attempts, previous, rejected_sets = [], [], [], []
    for attempt in range(min(6, request.maximum_alternatives * 2)):
        preference = ("profit", "turnaround", "deadhead")[attempt % 3]
        route, error = solve_route(vehicle, request, shipments, matrix, previous, preference, rejected_sets)
        if error:
            attempts.append(dict(status="route_search_stopped", reason=error))
            break
        previous.append([s.id for s in route["stops"]])
        if not route["selected"]:
            attempts.append(dict(status="empty_route", reason="no positive optional journey found"))
            break
        selected = {sid: shipments[sid] for sid in sorted(route["selected"])}
        ranks = {s.shipment_id: rank for rank, s in enumerate(s for s in route["stops"] if s.action == "delivery")}
        placements, errors, warnings = pack_route(vehicle, selected, ranks, request.fixed_placements)
        if errors:
            attempts.append(dict(status="packing_unresolved", reasons=errors))
            # Search a smaller candidate bundle after the conservative full-journey
            # floor arrangement fails. This is a heuristic search cut, not a proof
            # that these shipments cannot be carried with a different strategy.
            if route["selected"] - set(request.confirmed_ids):
                rejected_sets.append(route["selected"])
            continue
        findings, reactions = validate_journey(vehicle, selected, route["stops"], placements, request.fixed_placements)
        if findings:
            attempts.append(dict(status="validation_rejected", findings=[f.model_dump(mode="json") for f in findings]))
            continue
        for leg in route["legs"]:
            for name, value in reactions.get(leg.from_stop, {}).items():
                setattr(leg, name, value)
        confirmed, speculative, distance, duration, costs, profit = economics(vehicle, request, selected, route)
        if profit < request.costs.minimum_profit_cents and not request.confirmed_ids:
            attempts.append(dict(status="margin_rejected", reason="journey contribution is below the requested minimum"))
            continue
        # Explicitly reject optional shipments that reduce contribution when removed
        # from this stop order. Triangle distances/time remain exact matrix values.
        negative = []
        for sid in route["selected"] - set(request.confirmed_ids):
            reduced_stops = [s for s in route["stops"] if s.shipment_id != sid]
            reduced_distance = sum(matrix.distance_m[matrix.node_ids.index(a.id)][matrix.node_ids.index(b.id)]
                                   for a, b in zip(reduced_stops, reduced_stops[1:]))
            reduced_duration, reduced_tolls = 0, 0
            for origin, destination in zip(reduced_stops, reduced_stops[1:]):
                ai, bi = matrix.node_ids.index(origin.id), matrix.node_ids.index(destination.id)
                reduced_duration += matrix.duration_seconds[ai][bi]
                if origin.action in ("pickup", "delivery"):
                    reduced_duration += origin.location.service_seconds
                if destination.action in ("pickup", "delivery"):
                    reduced_duration = max(reduced_duration, math.ceil((destination.location.window_start - request.start_at).total_seconds()))
                reduced_tolls += matrix.toll_cents[ai][bi]
            reduced_variable = math.ceil(reduced_distance * vehicle.cost_cents_per_km / 1000) + \
                               math.ceil(reduced_duration * vehicle.labor_cents_per_hour / 3600) + reduced_tolls
            saved = costs["mileage"] + costs["labor"] + costs["tolls"] - reduced_variable
            amount = selected[sid].rate_cents
            total_revenue = confirmed + speculative
            fees = request.costs.handling_per_shipment_cents + costs["factoring"] - \
                   math.ceil((total_revenue - amount) * request.costs.factoring_basis_points / 10000)
            if selected[sid].rate_status != "confirmed":
                fees += request.costs.quoted_risk_cents
            if amount - fees - saved < 0:
                negative.append(sid)
        if negative:
            attempts.append(dict(status="incremental_margin_rejected", shipment_ids=negative))
            continue
        empty = sum(leg.distance_m for leg in route["legs"] if not leg.onboard)
        blockers = ["Pilot operation is not enabled; this is an operator-reviewed planning sandbox",
                    "Driver hours/break rules and route restrictions require operational verification"]
        if matrix.kind == "synthetic":
            blockers.append("Synthetic distances and times are estimates, not road-network feasibility")
        if not matrix.restrictions_verified or vehicle.restrictions_verified is not True:
            blockers.append("Vehicle-specific road restrictions and toll completeness are unverified")
        plan = JourneyPlan(id="plan-" + uuid.uuid4().hex, version=1, vehicle_id=vehicle.id,
            stop_ids=[s.id for s in route["stops"]], confirmed_shipments=sorted(route["selected"] & set(request.confirmed_ids)),
            speculative_shipments=sorted(route["selected"] - set(request.confirmed_ids)), confirmed_revenue_cents=confirmed,
            speculative_revenue_cents=speculative, cost_breakdown_cents=costs, distance_m=distance,
            solver_status="feasible", validation_errors=[], created_at=now,
            expires_at=min(datetime.fromisoformat(rows[s]["observation"]["permitted_expiry"]) for s in selected),
            objective=preference, stops=route["stops"], legs=route["legs"], placements=placements,
            source_versions={s: rows[s]["observation"]["content_hash"] for s in selected},
            source_names=sorted({rows[s]["observation"]["source"] for s in selected}),
            profit_cents=profit, profit_per_day_cents=round(profit * 86400 / duration) if duration else None,
            all_mile_rate_cents=round((confirmed + speculative) * 1609.344 / distance) if distance else None,
            duration_seconds=duration, empty_distance_m=empty, matrix_kind=matrix.kind,
            assumptions=["Upright, floor-only cargo; conservative fixed placements for the entire journey",
                         "Bounded alternative search; no global optimality claim",
                         "Per-day contribution normalizes planned duration; it is not a sales or utilization forecast",
                         "Quoted and unbooked return revenue are speculative"] +
                        ["Handling, factoring, risk and fixed fees use supplied parameters; defaults are zero"] +
                        (["Native cargo worker emitted diagnostics and was isolated/terminated"] if warnings else []),
            execution_blockers=blockers)
        plans.append(plan)
        attempts.append(dict(status="validated", plan_id=plan.id))
        if len(plans) >= request.maximum_alternatives:
            break
    plans.sort(key=lambda p: p.profit_cents, reverse=True)
    if plans:
        for plan in plans:
            plan.objective = "deadhead"
        plans[0].objective = "profit"
        remaining = plans[1:]
        if remaining:
            min(remaining, key=lambda p: p.duration_seconds).objective = "turnaround"
    return dict(plans=plans, excluded=rejected, attempts=attempts, status="validated" if plans else "no_validated_plan")
