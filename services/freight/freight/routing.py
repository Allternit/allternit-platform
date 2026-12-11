"""Paired optional shipments, single revenue penalty, service windows and per-leg mass."""
import math
from datetime import timedelta
from .contracts import PlannedStop, JourneyLeg


def build_nodes(vehicle, request, shipments):
    if not vehicle.location:
        raise ValueError("vehicle location is unknown")
    nodes = [(vehicle.id + "/start", vehicle.location, "start", None)]
    for sid, shipment in shipments.items():
        if sid not in request.onboard_ids:
            nodes.append((sid + "/pickup", shipment.pickup, "pickup", sid))
        nodes.append((sid + "/delivery", shipment.delivery, "delivery", sid))
    nodes.append((vehicle.id + "/end", request.end_location or vehicle.location, "end", None))
    return nodes


def solve_route(vehicle, request, shipments, matrix, prior_routes=(), preference="profit", rejected_sets=()):
    from ortools.constraint_solver import pywrapcp, routing_enums_pb2
    nodes = build_nodes(vehicle, request, shipments)
    if matrix.node_ids != [n[0] for n in nodes]:
        raise ValueError("matrix node order differs from the route request")
    if None in (vehicle.payload_g, vehicle.cost_cents_per_km, vehicle.labor_cents_per_hour, vehicle.driver_available_until):
        raise ValueError("vehicle payload, operating costs and driver availability are required")
    horizon = min(request.horizon_seconds, math.floor((vehicle.driver_available_until - request.start_at).total_seconds()))
    if horizon <= 0:
        raise ValueError("driver is unavailable during this horizon")
    manager = pywrapcp.RoutingIndexManager(len(nodes), 1, [0], [len(nodes) - 1])
    route = pywrapcp.RoutingModel(manager)
    solver = route.solver()
    mass = {sid: sum(p.mass_g for p in shipment.pieces) for sid, shipment in shipments.items()}
    services = [(n[1].service_seconds or 0) if n[2] in ("pickup", "delivery") else 0 for n in nodes]
    def arc_cost(i, j):
        a, b = manager.IndexToNode(i), manager.IndexToNode(j)
        cost = matrix.distance_m[a][b] * vehicle.cost_cents_per_km * 3600 // 1000 + matrix.toll_cents[a][b] * 3600
        if preference == "turnaround":
            cost += matrix.duration_seconds[a][b] * vehicle.labor_cents_per_hour
        if preference == "deadhead":
            cost += matrix.distance_m[a][b] * 36
        return cost
    route.SetArcCostEvaluatorOfAllVehicles(route.RegisterTransitCallback(arc_cost))
    transit = route.RegisterTransitCallback(lambda i, j: matrix.duration_seconds[manager.IndexToNode(i)][manager.IndexToNode(j)] + services[manager.IndexToNode(i)])
    route.AddDimension(transit, horizon, horizon, True, "Time")
    time = route.GetDimensionOrDie("Time")
    time.SetGlobalSpanCostCoefficient(vehicle.labor_cents_per_hour)
    route.AddDimension(route.RegisterTransitCallback(lambda i, j: 1), 0, len(nodes) + 1, True, "Order")
    order = route.GetDimensionOrDie("Order")
    demand = route.RegisterUnaryTransitCallback(lambda i: mass.get(nodes[manager.IndexToNode(i)][3], 0) *
        (1 if nodes[manager.IndexToNode(i)][2] == "pickup" else -1 if nodes[manager.IndexToNode(i)][2] == "delivery" else 0))
    route.AddDimensionWithVehicleCapacity(demand, 0, [vehicle.payload_g], False, "Mass")
    load = route.GetDimensionOrDie("Mass")
    initial_mass = sum(mass[sid] for sid in request.onboard_ids)
    if initial_mass > vehicle.payload_g:
        return None, "onboard cargo exceeds payload"
    load.CumulVar(route.Start(0)).SetValue(initial_mass)
    driving = route.RegisterTransitCallback(lambda i, j: matrix.duration_seconds[manager.IndexToNode(i)][manager.IndexToNode(j)])
    route.AddDimension(driving, 0, min(horizon, vehicle.driver_max_drive_seconds or horizon), True, "Driving")
    indices = {node[0]: manager.NodeToIndex(i) for i, node in enumerate(nodes[:-1])}
    pairs = {}
    for i, (node_id, stop, action, sid) in enumerate(nodes):
        if action not in ("pickup", "delivery"):
            continue
        index = manager.NodeToIndex(i)
        if stop.window_start is None or stop.window_end is None or stop.service_seconds is None:
            raise ValueError("shipment windows and service times are required")
        lower = max(0, math.ceil((stop.window_start - request.start_at).total_seconds()))
        upper = min(horizon, math.floor((stop.window_end - request.start_at).total_seconds()))
        if upper < lower:
            return None, "a window is outside the driver horizon"
        time.CumulVar(index).SetRange(lower, upper)
    for sid, shipment in shipments.items():
        delivery = indices[sid + "/delivery"]
        pickup = route.Start(0) if sid in request.onboard_ids else indices[sid + "/pickup"]
        pairs[sid] = (pickup, delivery)
        if sid not in request.onboard_ids:
            route.AddPickupAndDelivery(pickup, delivery)
            solver.Add(route.VehicleVar(pickup) == route.VehicleVar(delivery))
            solver.Add(route.ActiveVar(pickup) == route.ActiveVar(delivery))
            # Inactive nodes still need a satisfiable ordering; use <= with active offset.
            solver.Add(order.CumulVar(pickup) + route.ActiveVar(pickup) <= order.CumulVar(delivery))
        if sid not in request.confirmed_ids:
            amount = shipment.rate_cents or 0
            fees = request.costs.handling_per_shipment_cents + math.ceil(amount * request.costs.factoring_basis_points / 10000)
            if shipment.rate_status != "confirmed":
                fees += request.costs.quoted_risk_cents
            route.AddDisjunction([pickup, delivery], max(0, amount - fees) * 3600, 2)
    ids = list(shipments)
    for rejected in rejected_sets:
        solver.Add(sum(route.ActiveVar(pairs[sid][1]) for sid in rejected) <= len(rejected) - 1)
    for i, a in enumerate(ids):
        for b in ids[i + 1:]:
            sa, sb = shipments[a], shipments[b]
            if sa.exclusive_use or sb.exclusive_use or sa.coloading_permitted is not True or sb.coloading_permitted is not True:
                pa, da = pairs[a]
                pb, db = pairs[b]
                solver.Add(solver.IsLessVar(order.CumulVar(da), order.CumulVar(pb)) +
                    solver.IsLessVar(order.CumulVar(db), order.CumulVar(pa)) >= route.ActiveVar(da) + route.ActiveVar(db) - 1)
    for stop_id in request.frozen_stop_ids:
        if stop_id not in indices:
            raise ValueError("a frozen stop is absent from route candidates")
        solver.Add(route.ActiveVar(indices[stop_id]) == 1)
    for a, b in zip(request.frozen_stop_ids, request.frozen_stop_ids[1:]):
        solver.Add(order.CumulVar(indices[a]) < order.CumulVar(indices[b]))
    for previous in prior_routes:
        terms = [solver.IsDifferentCstVar(route.NextVar(indices[a]), route.End(0) if b == nodes[-1][0] else indices[b])
                 for a, b in zip(previous, previous[1:])]
        solver.Add(sum(terms) >= 1)
    parameters = pywrapcp.DefaultRoutingSearchParameters()
    parameters.first_solution_strategy = routing_enums_pb2.FirstSolutionStrategy.PARALLEL_CHEAPEST_INSERTION
    parameters.local_search_metaheuristic = routing_enums_pb2.LocalSearchMetaheuristic.GUIDED_LOCAL_SEARCH
    parameters.time_limit.FromSeconds(request.time_limit_seconds)
    assignment = route.SolveWithParameters(parameters)
    if assignment is None:
        return None, "no route found within budget; not proof of infeasibility"
    stops, legs, active = [], [], list(request.onboard_ids)
    index = route.Start(0)
    while True:
        number = manager.IndexToNode(index)
        node_id, location, action, sid = nodes[number]
        arrival = assignment.Value(time.CumulVar(index))
        if action == "pickup":
            active.append(sid)
        elif action == "delivery":
            active.remove(sid)
        stops.append(PlannedStop(id=node_id, shipment_id=sid, action=action, location=location,
                     arrival_at=request.start_at + timedelta(seconds=arrival),
                     departure_at=request.start_at + timedelta(seconds=arrival + services[number]), onboard_after=list(active)))
        if route.IsEnd(index):
            break
        next_index = assignment.Value(route.NextVar(index))
        next_number = manager.IndexToNode(next_index)
        legs.append(JourneyLeg(from_stop=node_id, to_stop=nodes[next_number][0],
                    distance_m=matrix.distance_m[number][next_number], duration_seconds=matrix.duration_seconds[number][next_number],
                    onboard=list(active)))
        index = next_index
    tolls = sum(matrix.toll_cents[matrix.node_ids.index(leg.from_stop)][matrix.node_ids.index(leg.to_stop)] for leg in legs)
    return dict(stops=stops, legs=legs, selected={s.shipment_id for s in stops if s.shipment_id}, toll_cents=tolls), None
