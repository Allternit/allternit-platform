//! Delivery route optimization. Coordinates and solutions are private operational
//! data: never put the VROOM body, endpoint, or transport errors in logs/events.
use super::{ctx, fire, log_event, new_id, s, Cap, DlError, DlResult, Emit};
use crate::ApiState;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::post,
    Json, Router,
};
use chrono::{DateTime, NaiveDate, TimeZone, Timelike, Utc};
use chrono_tz::Tz;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

pub fn routes() -> Router<Arc<ApiState>> {
    Router::new().route("/api/v2/delivery/routes/optimize", post(optimize))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Optimize {
    date: NaiveDate,
    truck_ids: Option<Vec<String>>,
    #[serde(default = "yes")]
    keep_locked: bool,
}
fn yes() -> bool {
    true
}
fn failed(code: &'static str) -> DlError {
    DlError::new(
        StatusCode::BAD_GATEWAY,
        "optimize_failed",
        "Routing could not produce a safe plan.",
    )
    .with(json!({"detail_code": code}))
}
fn conflict() -> DlError {
    DlError::new(
        StatusCode::CONFLICT,
        "route_in_progress",
        "Only pending stops on draft or published routes can be optimized.",
    )
}
fn number(v: &Value, key: &str) -> DlResult<f64> {
    v[key]
        .as_f64()
        .filter(|n| n.is_finite())
        .ok_or_else(|| DlError::bad("Routing requires valid coordinates, sizes and work hours."))
}
fn location(v: &Value, lng: &str, lat: &str) -> DlResult<Value> {
    let (x, y) = (number(v, lng)?, number(v, lat)?);
    if !(-180.0..=180.0).contains(&x) || !(-90.0..=90.0).contains(&y) {
        return Err(DlError::bad("Routing coordinates are out of range."));
    }
    Ok(json!([x, y]))
}
fn units(n: f64) -> DlResult<i64> {
    if !n.is_finite() || n < 0.0 || n * 100.0 > i32::MAX as f64 {
        return Err(DlError::bad(
            "Routing needs non-negative item sizes and positive truck capacities.",
        ));
    }
    Ok((n * 100.0).round() as i64)
}
// Civil seconds are deliberately used on both sides, including DST dates.
fn seconds(value: &Value, date: NaiveDate, tz: Tz) -> DlResult<i64> {
    let t = DateTime::parse_from_rfc3339(
        value
            .as_str()
            .ok_or_else(|| DlError::bad("A booked order needs a time window."))?,
    )
    .map_err(|_| DlError::bad("Invalid routing timestamp."))?
    .with_timezone(&tz);
    Ok((t.date_naive() - date).num_days() * 86400 + i64::from(t.num_seconds_from_midnight()))
}
fn timestamp(date: NaiveDate, seconds: i64, tz: Tz) -> DlResult<DateTime<Utc>> {
    let local = date
        .and_hms_opt(0, 0, 0)
        .ok_or_else(DlError::internal)?
        .checked_add_signed(chrono::Duration::seconds(seconds))
        .ok_or_else(|| failed("arrival"))?;
    tz.from_local_datetime(&local)
        .single()
        .map(|t| t.with_timezone(&Utc))
        .ok_or_else(|| failed("ambiguous_local_time"))
}
#[derive(Clone, Debug)]
struct Task {
    order: String,
    kind: &'static str,
    step_type: &'static str,
    amount: i64,
    service: i64,
    window: Option<(i64, i64)>,
}
#[derive(Clone)]
struct Problem {
    request: Value,
    tasks: BTreeMap<i64, Task>,
    trucks: Vec<Value>,
    locks: BTreeMap<usize, Vec<i64>>,
    pinned: BTreeMap<i64, usize>,
    locked_times: BTreeMap<i64, i64>,
    assigned_trucks: BTreeMap<i64, usize>,
}

fn build(
    workspace: &Value,
    trucks: Vec<Value>,
    orders: &[Value],
    stops: &[Value],
    date: NaiveDate,
    tz: Tz,
    keep: bool,
) -> DlResult<Problem> {
    let depot = location(workspace, "warehouse_lng", "warehouse_lat")?;
    let start = number(workspace, "day_start_min")? as i64 * 60;
    let end = number(workspace, "day_end_min")? as i64 * 60;
    if start < 0 || end > 86400 || end <= start {
        return Err(DlError::bad(
            "Work hours must start and end on the route date.",
        ));
    }
    let mut skill_map = BTreeMap::<String, i64>::new();
    for t in &trucks {
        for skill in t["skills"].as_array().into_iter().flatten() {
            let name = skill.as_str().ok_or_else(DlError::internal)?;
            let next = skill_map.len() as i64 + 1;
            skill_map.entry(name.into()).or_insert(next);
        }
    }
    let mut vehicles = Vec::new();
    for (i, t) in trucks.iter().enumerate() {
        let capacity = units(number(t, "capacity_units")?)?;
        if capacity == 0 {
            return Err(DlError::bad(
                "Every selected truck needs a positive capacity.",
            ));
        }
        let skills: Vec<i64> = t["skills"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().and_then(|s| skill_map.get(s).copied()))
            .collect();
        vehicles.push(json!({"id":i,"start":depot,"end":depot,"capacity":[capacity],"skills":skills,"time_window":[start,end]}));
    }
    let mut tasks = BTreeMap::new();
    let mut shipments = Vec::new();
    for (k, o) in orders.iter().enumerate() {
        let id = s(o, "id").ok_or_else(DlError::internal)?;
        let type_key = s(o, "type_key")
            .filter(|k| super::orders::TYPE_KEYS.contains(k))
            .ok_or_else(|| DlError::bad("Order type is not supported by routing."))?;
        let removal_only = type_key == "removal_only";
        let transfer = type_key == "transfer";
        // No explicit same-location collection field exists in the shared
        // schema. An absent destination must never be guessed from the origin.
        if transfer {
            let missing: Vec<&str> = ["lat", "lng"]
                .into_iter()
                .filter(|key| o[*key].is_null())
                .collect();
            if !missing.is_empty() {
                return Err(DlError::missing_fields(&missing));
            }
        }
        // Transfer keeps pickup + handoff kinds. It never creates a removal
        // or an en-route step; S3's actions_for refuses start for this type.
        let pickup = if !removal_only
            && (s(o, "pickup_location") == Some("store")
                || (transfer && s(o, "pickup_location").is_none() && !o["store"].is_null()))
        {
            location(&o["store"], "lng", "lat")?
        } else {
            depot.clone()
        };
        if !removal_only
            && s(o, "pickup_location").is_some_and(|p| !matches!(p, "" | "store" | "warehouse"))
        {
            return Err(DlError::bad(
                "Set pickup_location to store or warehouse before optimizing.",
            ));
        }
        let customer = location(o, "lng", "lat")?;
        let a = seconds(&o["window_start"], date, tz)?;
        let b = seconds(&o["window_end"], date, tz)?;
        if a < 0 || b > 86400 || a >= b {
            return Err(DlError::bad(
                "Booked windows must be within the route date.",
            ));
        }
        let ready = if removal_only || o["ready_at"].is_null() {
            start
        } else {
            seconds(&o["ready_at"], date, tz)?.max(start)
        };
        if ready > end {
            return Err(DlError::bad("An order is not ready during this work day."));
        }
        let mut normal = 0.0;
        let mut removal = 0.0;
        let mut count = 0i64;
        let mut has_removal = false;
        for item in o["items"].as_array().into_iter().flatten() {
            let qty = item["qty"]
                .as_i64()
                .filter(|q| *q > 0 && *q <= 10000)
                .ok_or_else(|| DlError::bad("Invalid item quantity."))?;
            let size = number(item, "size_units")?;
            if size < 0.0 {
                return Err(DlError::bad("Item size cannot be negative."));
            }
            count += qty;
            if removal_only || item["is_removal"] == true {
                has_removal = true;
                removal += size * qty as f64;
            } else {
                normal += size * qty as f64;
            }
        }
        if count == 0 || count > 10000 {
            return Err(DlError::bad(
                "Routing requires between 1 and 10000 items per order.",
            ));
        }
        let service = 600 + 120 * (count - 1) + if has_removal { 900 } else { 0 };
        let base = (k as i64 + 1) * 10;
        let mut add = |suffix, kind, step_type, amount, service, window| {
            tasks.insert(
                base + suffix,
                Task {
                    order: id.into(),
                    kind,
                    step_type,
                    amount,
                    service,
                    window,
                },
            );
        };
        if has_removal && !matches!(type_key, "delivery_removal" | "removal_only") {
            return Err(DlError::bad("Use a removal order type for removal items."));
        }
        if !removal_only {
            let n = units(normal)?;
            add(1, "pickup", "pickup", n, 300, Some((ready, end)));
            add(2, "delivery", "delivery", n, service, Some((a, b)));
            shipments.push(json!({"pickup":{"id":base+1,"location":pickup,"service":300,"time_windows":[[ready,end]]},"delivery":{"id":base+2,"location":customer,"service":service,"time_windows":[[a,b]]},"amount":[n],"skills":[]}));
        }
        if has_removal {
            let dump = location(workspace, "dump_lng", "dump_lat")?;
            let n = units(removal)?;
            // A standalone removal has its own service time. For a combined
            // visit handling is already counted in the normal delivery.
            let removal_service = if removal_only {
                900 + 120 * (count - 1)
            } else {
                0
            };
            add(3, "removal", "pickup", n, removal_service, Some((a, b)));
            add(4, "dump", "delivery", n, 300, None);
            shipments.push(json!({"pickup":{"id":base+3,"location":customer,"service":removal_service,"time_windows":[[a,b]]},"delivery":{"id":base+4,"location":dump,"service":300},"amount":[n],"skills":[]}));
        }
    }
    let mut locks = BTreeMap::<usize, Vec<i64>>::new();
    let mut pinned = BTreeMap::new();
    if keep {
        for stop in stops.iter().filter(|v| v["locked"] == true) {
            let id = tasks
                .iter()
                .find(|(_, t)| {
                    Some(t.order.as_str()) == s(stop, "order_id") && Some(t.kind) == s(stop, "kind")
                })
                .map(|(id, _)| *id)
                .ok_or_else(|| failed("locked_order_missing"))?;
            let vehicle = trucks
                .iter()
                .position(|t| s(t, "id") == s(stop, "truck_id"))
                .ok_or_else(DlError::internal)?;
            locks.entry(vehicle).or_default().push(id);
            pinned.insert(id, vehicle);
        }
    }
    // Per-truck skills also pin every shipment of a locked customer visit.
    // Steps alone can be treated as a seed by VROOM's default solver.
    let mut locked_skill_map = BTreeMap::new();
    let mut order_trucks = BTreeMap::new();
    for (id, vehicle) in &pinned {
        let order = tasks[id].order.clone();
        if order_trucks
            .insert(order, *vehicle)
            .is_some_and(|old| old != *vehicle)
        {
            return Err(DlError::bad(
                "An order has locked stops on multiple trucks.",
            ));
        }
    }
    for (vehicle, _) in &locks {
        let skill = skill_map.len() as i64 + *vehicle as i64 + 1;
        vehicles[*vehicle]["skills"]
            .as_array_mut()
            .ok_or_else(DlError::internal)?
            .push(json!(skill));
        locked_skill_map.insert(vehicle.to_string(), skill);
        for shipment in &mut shipments {
            let id = shipment["pickup"]["id"]
                .as_i64()
                .ok_or_else(DlError::internal)?;
            if order_trucks.get(&tasks[&id].order) == Some(vehicle) {
                shipment["skills"] = json!([skill]);
            }
        }
    }
    let mut locked_times = BTreeMap::new();
    for (vehicle, ids) in &locks {
        let mut steps = vec![json!({"type":"start"})];
        for id in ids {
            let t = &tasks[id];
            let mut step = json!({"type":t.step_type,"id":id});
            let stop = stops
                .iter()
                .find(|v| {
                    Some(t.order.as_str()) == s(v, "order_id") && Some(t.kind) == s(v, "kind")
                })
                .ok_or_else(DlError::internal)?;
            if !stop["eta"].is_null() {
                let eta = seconds(&stop["eta"], date, tz)?;
                locked_times.insert(*id, eta);
                step["service_after"] = json!(eta);
                step["service_before"] = json!(eta);
            }
            steps.push(step);
        }
        steps.push(json!({"type":"end"}));
        vehicles[*vehicle]["steps"] = json!(steps);
    }
    let truck_map: BTreeMap<String, Value> = trucks
        .iter()
        .enumerate()
        .map(|(i, t)| (i.to_string(), t["id"].clone()))
        .collect();
    let assigned_trucks: BTreeMap<i64, usize> = tasks
        .iter()
        .filter_map(|(id, t)| order_trucks.get(&t.order).map(|v| (*id, *v)))
        .collect();
    let task_map: BTreeMap<String, Value> = tasks
        .iter()
        .map(|(id, t)| (id.to_string(), json!({"order_id":t.order,"kind":t.kind})))
        .collect();
    Ok(Problem {
        request: json!({"vehicles":vehicles,"shipments":shipments,"options":{"g":true},"_delivery":{"trucks":truck_map,"skills":skill_map,"locked_skills":locked_skill_map,"tasks":task_map}}),
        tasks,
        trucks,
        locks,
        pinned,
        assigned_trucks,
        locked_times,
    })
}

#[derive(Debug)]
struct Planned {
    vehicle: usize,
    steps: Vec<(i64, i64, i64)>,
    solution: Value,
    suggestions: Vec<Value>,
}
// Strictly validate the complete response before the first write. Never infer
// identity from response order and never trust returned ids or load blindly.
fn map_solution(p: &Problem, answer: &Value) -> DlResult<(Vec<Planned>, Vec<Value>)> {
    if answer["code"].as_i64() != Some(0) {
        return Err(failed("router_code"));
    }
    let routes = answer["routes"]
        .as_array()
        .ok_or_else(|| failed("routes"))?;
    let unassigned = answer["unassigned"]
        .as_array()
        .ok_or_else(|| failed("unassigned"))?;
    let mut seen = BTreeSet::new();
    let mut vehicles = BTreeSet::new();
    let mut placement = BTreeMap::<i64, (usize, usize)>::new();
    let mut plans = Vec::new();
    for route in routes {
        let v = route["vehicle"]
            .as_u64()
            .filter(|v| *v < p.trucks.len() as u64)
            .ok_or_else(|| failed("vehicle"))? as usize;
        if !vehicles.insert(v) {
            return Err(failed("duplicate_vehicle"));
        }
        let cap = units(number(&p.trucks[v], "capacity_units")?)?;
        let mut steps = Vec::new();
        let mut suggestions = Vec::new();
        let mut load = 0i64;
        let mut last = 0i64;
        let raw = route["steps"].as_array().ok_or_else(|| failed("steps"))?;
        if raw.first().and_then(|v| s(v, "type")) != Some("start")
            || raw.last().and_then(|v| s(v, "type")) != Some("end")
        {
            return Err(failed("endpoints"));
        }
        for step in raw {
            let typ = s(step, "type").ok_or_else(|| failed("step_type"))?;
            if matches!(typ, "start" | "end") {
                continue;
            }
            let id = step["id"].as_i64().ok_or_else(|| failed("step_id"))?;
            let t = p.tasks.get(&id).ok_or_else(|| failed("unknown_task"))?;
            if typ != t.step_type || !seen.insert(id) {
                return Err(failed("duplicate_or_wrong_task"));
            }
            if p.assigned_trucks.get(&id).is_some_and(|truck| *truck != v) {
                return Err(failed("locked_truck"));
            }
            let arrival = step["arrival"]
                .as_i64()
                .filter(|x| (0..=172800).contains(x))
                .ok_or_else(|| failed("arrival"))?;
            if arrival < last {
                return Err(failed("sequence_time"));
            }
            let waiting = step["waiting_time"].as_i64().unwrap_or(0);
            if !(0..=172800).contains(&waiting) {
                return Err(failed("waiting_time"));
            }
            let service_at = arrival + waiting;
            if p.locked_times
                .get(&id)
                .is_some_and(|eta| *eta != service_at)
            {
                return Err(failed("locked_time"));
            }
            if t.window.is_some_and(|(start, _)| service_at < start) {
                return Err(failed("early_service"));
            }
            let service = step["service"]
                .as_i64()
                .filter(|s| *s == t.service)
                .ok_or_else(|| failed("service"))?;
            if step["violations"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|v| !matches!(s(v, "cause"), Some("lead_time" | "delay")))
            {
                return Err(failed("constraint_violation"));
            }
            let hours = &p.request["vehicles"][v]["time_window"];
            if service_at < hours[0].as_i64().ok_or_else(DlError::internal)?
                || service_at + service > hours[1].as_i64().ok_or_else(DlError::internal)?
            {
                return Err(failed("work_day"));
            }
            last = service_at + service;
            // A shipment must be picked up before delivery, on this vehicle.
            if typ == "delivery"
                && !placement
                    .get(&(id - 1))
                    .is_some_and(|(truck, _)| *truck == v)
            {
                return Err(failed("shipment_precedence"));
            }
            load += if typ == "pickup" { t.amount } else { -t.amount };
            if load < 0 || load > cap {
                return Err(failed("capacity"));
            }
            if load * 100 > cap * 85 {
                suggestions.push(json!({"after_order_id":t.order,"after_kind":t.kind,"used_units":load as f64/100.0,"capacity_units":cap as f64/100.0,"suggestion":"dump_run"}));
            }
            placement.insert(id, (v, steps.len()));
            steps.push((id, arrival, service));
        }
        if load != 0 {
            return Err(failed("remaining_load"));
        }
        let actual: Vec<i64> = steps
            .iter()
            .map(|x| x.0)
            .filter(|id| p.pinned.contains_key(id))
            .collect();
        if actual != p.locks.get(&v).cloned().unwrap_or_default() {
            return Err(failed("locked_sequence"));
        }
        let mut solution = route.clone();
        let mut stored_load = 0i64;
        for step in solution["steps"]
            .as_array_mut()
            .ok_or_else(|| failed("steps"))?
        {
            if let Some(task) = step["id"].as_i64().and_then(|id| p.tasks.get(&id)) {
                stored_load += if task.step_type == "pickup" {
                    task.amount
                } else {
                    -task.amount
                };
            }
            step["load"] = json!([stored_load]);
        }
        solution["summary"] = answer["summary"].clone();
        plans.push(Planned {
            vehicle: v,
            steps,
            solution,
            suggestions,
        });
    }
    let mut out = Vec::new();
    for u in unassigned {
        let id = u["id"].as_i64().ok_or_else(|| failed("unassigned_id"))?;
        let t = p
            .tasks
            .get(&id)
            .ok_or_else(|| failed("unknown_unassigned"))?;
        if s(u, "type") != Some(t.step_type) || !seen.insert(id) || p.pinned.contains_key(&id) {
            return Err(failed("unassigned_task"));
        }
        // VROOM does not return an authoritative cause for every unassigned
        // task. Capacity is provable here; avoid guessing window/skill causes.
        let maximum = p
            .trucks
            .iter()
            .map(|v| number(v, "capacity_units").and_then(units))
            .collect::<DlResult<Vec<_>>>()?
            .into_iter()
            .max()
            .unwrap_or(0);
        let reason = if t.amount > maximum {
            "capacity"
        } else {
            "unknown"
        };
        out.push(json!({"order_id":t.order,"kind":t.kind,"reason":reason}));
    }
    if seen.len() != p.tasks.len() {
        return Err(failed("missing_tasks"));
    }
    for (id, t) in &p.tasks {
        if t.step_type == "pickup"
            && placement.get(id).map(|x| x.0) != placement.get(&(id + 1)).map(|x| x.0)
        {
            return Err(failed("partial_shipment"));
        }
        if t.kind == "removal" && p.tasks.contains_key(&(id - 1)) {
            let delivery = placement.get(&(id - 1));
            let removal = placement.get(id);
            // Never schedule a removal on another truck, before delivery, or
            // leave half of this customer's visit unassigned.
            if delivery.map(|x| x.0) != removal.map(|x| x.0)
                || matches!((delivery,removal),(Some(a),Some(b)) if a.1+1!=b.1)
            {
                return Err(failed("removal_visit"));
            }
        }
    }
    for id in p.pinned.keys() {
        if !placement.contains_key(id) {
            return Err(failed("locked_missing"));
        }
    }
    Ok((plans, out))
}

// Pass one assigns normal shipments (plus standalone removals). Combined
// removals are omitted until their normal shipment has a truck and visit time.
fn assignment_problem(original: &Problem) -> DlResult<Problem> {
    let mut p = original.clone();
    let combined: BTreeSet<i64> = p
        .tasks
        .iter()
        .filter(|(id, t)| t.kind == "removal" && p.tasks.contains_key(&(*id - 1)))
        .map(|(id, _)| *id)
        .collect();
    for id in &combined {
        // A locked removal time also constrains the preceding normal visit.
        if let Some(at) = p.locked_times.get(id).copied() {
            let normal = *id - 1;
            let service = p.tasks[&normal].service;
            let at = at
                .checked_sub(service)
                .ok_or_else(|| failed("locked_group_time"))?;
            let task = p.tasks.get_mut(&normal).ok_or_else(DlError::internal)?;
            if task.window.is_some_and(|(a, b)| at < a || at > b)
                || p.locked_times.get(&normal).is_some_and(|t| *t != at)
            {
                return Err(failed("locked_group_time"));
            }
            task.window = Some((at, at));
            p.locked_times.insert(normal, at);
            for shipment in p.request["shipments"]
                .as_array_mut()
                .ok_or_else(DlError::internal)?
            {
                if shipment["delivery"]["id"].as_i64() == Some(normal) {
                    shipment["delivery"]["time_windows"] = json!([[at, at]]);
                }
            }
        }
        p.tasks.remove(id);
        p.tasks.remove(&(id + 1));
    }
    let present: BTreeSet<i64> = p.tasks.keys().copied().collect();
    p.request["shipments"]
        .as_array_mut()
        .ok_or_else(DlError::internal)?
        .retain(|v| {
            v["pickup"]["id"]
                .as_i64()
                .is_some_and(|id| present.contains(&id))
        });
    p.pinned.retain(|id, _| present.contains(id));
    p.locked_times.retain(|id, _| present.contains(id));
    p.assigned_trucks.retain(|id, _| present.contains(id));
    for ids in p.locks.values_mut() {
        ids.retain(|id| present.contains(id));
    }
    for vehicle in p.request["vehicles"]
        .as_array_mut()
        .ok_or_else(DlError::internal)?
    {
        if let Some(steps) = vehicle["steps"].as_array_mut() {
            steps.retain(|v| {
                v["id"]
                    .as_i64()
                    .map(|id| present.contains(&id))
                    .unwrap_or(true)
            });
        }
    }
    // A normal assignment must have room for its eventual removal as well.
    // Per-order eligibility skills express this without reserving removal load
    // on the normal pickup leg or inventing item/workspace skill settings.
    let mut next = next_private_skill(&p)?;
    for id in combined {
        let required = original.tasks[&id]
            .amount
            .max(original.tasks[&(id - 1)].amount);
        let skill = next;
        next += 1;
        for (v, truck) in p.trucks.iter().enumerate() {
            if units(number(truck, "capacity_units")?)? >= required {
                p.request["vehicles"][v]["skills"]
                    .as_array_mut()
                    .ok_or_else(DlError::internal)?
                    .push(json!(skill));
            }
        }
        for shipment in p.request["shipments"]
            .as_array_mut()
            .ok_or_else(DlError::internal)?
        {
            if shipment["delivery"]["id"].as_i64() == Some(id - 1) {
                shipment["skills"]
                    .as_array_mut()
                    .ok_or_else(DlError::internal)?
                    .push(json!(skill));
            }
        }
    }
    Ok(p)
}
fn next_private_skill(p: &Problem) -> DlResult<i64> {
    let vehicles = p.request["vehicles"]
        .as_array()
        .ok_or_else(DlError::internal)?;
    Ok(vehicles
        .iter()
        .flat_map(|v| v["skills"].as_array().into_iter().flatten())
        .filter_map(Value::as_i64)
        .max()
        .unwrap_or(0)
        + 1)
}

// Mutates the original problem into the exact final request, retaining its full
// task map so first-pass unassigned orders can be accounted for atomically.
fn pin_groups(p: &mut Problem, first: &Problem, answer: &Value) -> DlResult<Vec<Value>> {
    let (plans, _) = map_solution(first, answer)?;
    let mut orders = BTreeMap::<String, usize>::new();
    let mut service_at = BTreeMap::new();
    for plan in &plans {
        for (id, _, _) in &plan.steps {
            orders.insert(first.tasks[id].order.clone(), plan.vehicle);
        }
    }
    for route in answer["routes"]
        .as_array()
        .ok_or_else(|| failed("routes"))?
    {
        for step in route["steps"].as_array().ok_or_else(|| failed("steps"))? {
            if let Some(id) = step["id"].as_i64() {
                let arrival = step["arrival"].as_i64().ok_or_else(|| failed("arrival"))?;
                service_at.insert(id, arrival + step["waiting_time"].as_i64().unwrap_or(0));
            }
        }
    }
    if p.pinned
        .keys()
        .any(|id| !orders.contains_key(&p.tasks[id].order))
    {
        return Err(failed("locked_missing"));
    }
    let mut unassigned = Vec::new();
    for (id, task) in &p.tasks {
        if !orders.contains_key(&task.order) {
            unassigned.push(json!({"id":id,"type":task.step_type}));
        }
    }
    let included: BTreeSet<i64> = p
        .tasks
        .iter()
        .filter(|(_, t)| orders.contains_key(&t.order))
        .map(|(id, _)| *id)
        .collect();
    p.request["shipments"]
        .as_array_mut()
        .ok_or_else(DlError::internal)?
        .retain(|v| {
            v["pickup"]["id"]
                .as_i64()
                .is_some_and(|id| included.contains(&id))
        });
    let first_skill = next_private_skill(p)?;
    let mut truck_skills = BTreeMap::new();
    for v in 0..p.trucks.len() {
        let skill = first_skill + v as i64;
        truck_skills.insert(v, skill);
        p.request["vehicles"][v]["skills"]
            .as_array_mut()
            .ok_or_else(DlError::internal)?
            .push(json!(skill));
    }
    for (id, task) in &p.tasks {
        if let Some(v) = orders.get(&task.order) {
            p.assigned_trucks.insert(*id, *v);
        }
    }
    for shipment in p.request["shipments"]
        .as_array_mut()
        .ok_or_else(DlError::internal)?
    {
        let id = shipment["pickup"]["id"]
            .as_i64()
            .ok_or_else(DlError::internal)?;
        let task = &p.tasks[&id];
        let v = orders[&task.order];
        shipment["skills"]
            .as_array_mut()
            .ok_or_else(DlError::internal)?
            .push(json!(truck_skills[&v]));
    }
    // Fix delivery service start and the zero-service removal pickup immediately
    // after the combined customer service. With positive intervening task
    // durations this also enforces adjacency; response validation checks it.
    let grouped: Vec<i64> = p
        .tasks
        .iter()
        .filter(|(id, t)| {
            t.kind == "removal" && p.tasks.contains_key(&(*id - 1)) && orders.contains_key(&t.order)
        })
        .map(|(id, _)| *id)
        .collect();
    for removal in grouped {
        let delivery = removal - 1;
        let at = service_at[&delivery];
        if p.tasks[&delivery]
            .window
            .is_some_and(|(a, b)| at < a || at > b)
        {
            return Err(failed("group_window"));
        }
        let collected = at + p.tasks[&delivery].service;
        for (id, time) in [(delivery, at), (removal, collected)] {
            if p.locked_times.get(&id).is_some_and(|old| *old != time) {
                return Err(failed("locked_group_time"));
            }
            p.locked_times.insert(id, time);
            // The original booked window bounds delivery's service start.
            // The removal load is collected at the end of that same service.
            if id == removal {
                p.tasks.get_mut(&id).ok_or_else(DlError::internal)?.window = Some((time, time));
            }
            for shipment in p.request["shipments"]
                .as_array_mut()
                .ok_or_else(DlError::internal)?
            {
                for kind in ["pickup", "delivery"] {
                    if shipment[kind]["id"].as_i64() == Some(id) {
                        shipment[kind]["time_windows"] = json!([[time, time]]);
                    }
                }
            }
        }
    }
    p.request["_delivery"]["grouping"] = json!({"passes":2,"order_trucks":orders,"truck_skills":truck_skills,"fixed_service_times":p.locked_times,"assignment_request":first.request,"assignment_solution":answer});
    Ok(unassigned)
}

// VROOM may unassign one independently feasible shipment of a customer visit.
// Drop the WHOLE order before persistence; never keep just its furniture leg.
// Removed tasks can only reduce other orders' load and leave their service
// times unchanged. Locked orders may not be dropped.
fn complete_groups(p: &Problem, mut answer: Value, mut deferred: Vec<Value>) -> DlResult<Value> {
    let unassigned = answer["unassigned"]
        .as_array()
        .ok_or_else(|| failed("unassigned"))?;
    // Unknown/duplicate ids must be caught even when their order is pruned.
    let mut seen = BTreeSet::new();
    let mut assigned = BTreeMap::<String, BTreeSet<i64>>::new();
    for route in answer["routes"]
        .as_array()
        .ok_or_else(|| failed("routes"))?
    {
        for step in route["steps"].as_array().ok_or_else(|| failed("steps"))? {
            if matches!(s(step, "type"), Some("start" | "end")) {
                continue;
            }
            let id = step["id"].as_i64().ok_or_else(|| failed("step_id"))?;
            let task = p.tasks.get(&id).ok_or_else(|| failed("unknown_task"))?;
            if s(step, "type") != Some(task.step_type) || !seen.insert(id) {
                return Err(failed("duplicate_or_wrong_task"));
            }
            assigned.entry(task.order.clone()).or_default().insert(id);
        }
    }
    let mut dropped = BTreeSet::new();
    for step in unassigned.iter().chain(deferred.iter()) {
        let id = step["id"].as_i64().ok_or_else(|| failed("unassigned_id"))?;
        let task = p
            .tasks
            .get(&id)
            .ok_or_else(|| failed("unknown_unassigned"))?;
        if s(step, "type") != Some(task.step_type) || !seen.insert(id) {
            return Err(failed("unassigned_task"));
        }
        if assigned.contains_key(&task.order) {
            dropped.insert(task.order.clone());
        }
    }
    if seen.len() != p.tasks.len() {
        return Err(failed("missing_tasks"));
    }
    for id in p.pinned.keys() {
        if dropped.contains(&p.tasks[id].order) {
            return Err(failed("locked_missing"));
        }
    }
    let mut changed = false;
    for route in answer["routes"]
        .as_array_mut()
        .ok_or_else(|| failed("routes"))?
    {
        let steps = route["steps"]
            .as_array_mut()
            .ok_or_else(|| failed("steps"))?;
        let before = steps.len();
        steps.retain(|step| {
            step["id"]
                .as_i64()
                .and_then(|id| p.tasks.get(&id))
                .map(|t| !dropped.contains(&t.order))
                .unwrap_or(true)
        });
        if before != steps.len() {
            changed = true;
            let mut kept = steps.clone();
            for step in &mut kept {
                if let Some(fields) = step.as_object_mut() {
                    fields.remove("distance");
                    fields.remove("duration");
                }
            }
            *route = json!({"vehicle":route["vehicle"],"steps":kept,"geometry":null,"replanned_subset":true});
        }
    }
    if changed {
        answer["summary"] = Value::Null;
    }
    let out = answer["unassigned"]
        .as_array_mut()
        .ok_or_else(|| failed("unassigned"))?;
    out.append(&mut deferred);
    for task in assigned
        .iter()
        .filter(|(order, _)| dropped.contains(*order))
        .flat_map(|(_, ids)| ids)
    {
        out.push(json!({"id":task,"type":p.tasks[task].step_type}));
    }
    // Same truck, adjacent same-customer steps, all loads, locks, complete
    // shipments, and every task identity are rechecked on the final plan.
    map_solution(p, &answer)?;
    Ok(answer)
}
async fn solve_grouped(p: &mut Problem, url: &str, token: Option<&str>) -> DlResult<Value> {
    let combined = p
        .tasks
        .iter()
        .any(|(id, t)| t.kind == "removal" && p.tasks.contains_key(&(id - 1)));
    if !combined {
        return solve(p, url, token).await;
    }
    let first = assignment_problem(p)?;
    let assignment = solve(&first, url, token).await?;
    let deferred = pin_groups(p, &first, &assignment)?;
    let answer = if p.request["shipments"]
        .as_array()
        .ok_or_else(DlError::internal)?
        .is_empty()
    {
        json!({"code":0,"routes":[],"unassigned":[],"summary":{}})
    } else {
        solve(p, url, token).await?
    };
    complete_groups(p, answer, deferred)
}

async fn solve(p: &Problem, url: &str, token: Option<&str>) -> DlResult<Value> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| failed("client"))?;
    let mut body = p.request.clone();
    body.as_object_mut()
        .ok_or_else(DlError::internal)?
        .remove("_delivery");
    let mut req = client
        .post(format!("{}/", url.trim_end_matches('/')))
        .json(&body);
    if let Some(t) = token {
        req = req.bearer_auth(t);
    }
    let mut response = req.send().await.map_err(|_| failed("transport"))?;
    if !response.status().is_success() {
        return Err(failed("http_status"));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| failed("body"))? {
        if bytes.len() + chunk.len() > 8 * 1024 * 1024 {
            return Err(failed("response_too_large"));
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| failed("json"))
}

async fn optimize(
    State(state): State<Arc<ApiState>>,
    headers: HeaderMap,
    Json(input): Json<Optimize>,
) -> DlResult<Json<Value>> {
    let ctx = ctx(&state, &headers).await?;
    ctx.need(Cap::OrdersWrite)?;
    if input.truck_ids.as_ref().is_some_and(|ids| {
        ids.is_empty() || ids.len() > 100 || ids.iter().collect::<BTreeSet<_>>().len() != ids.len()
    }) {
        return Err(DlError::bad(
            "truck_ids must contain 1 to 100 distinct trucks.",
        ));
    }
    let url = std::env::var("ROUTING_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            DlError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "routing_unavailable",
                "Set ROUTING_URL to the private VROOM service to optimize routes.",
            )
        })?;
    let token = std::env::var("ROUTING_TOKEN")
        .ok()
        .filter(|s| !s.is_empty());
    let tz: Tz = ctx
        .tz
        .parse()
        .map_err(|_| DlError::bad("Workspace timezone is invalid."))?;
    // Count attempts, including failed solver calls. Serialize the workspace's
    // admission check, then release it before taking operational row locks.
    let mut admission = state.db.begin().await?;
    sqlx::query("SET LOCAL lock_timeout = '5s'")
        .execute(&mut *admission)
        .await?;
    sqlx::query("SELECT id FROM dl_workspaces WHERE id=$1 FOR UPDATE")
        .bind(&ctx.workspace_id)
        .execute(&mut *admission)
        .await?;
    let attempts: i64=sqlx::query_scalar("SELECT count(*) FROM dl_events WHERE workspace_id=$1 AND kind='route.optimize_requested' AND at > now()-interval '1 minute'").bind(&ctx.workspace_id).fetch_one(&mut *admission).await?;
    if attempts >= 6 {
        return Err(DlError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limited",
            "Wait before optimizing again.",
        ));
    }
    log_event(
        &mut admission,
        &ctx.workspace_id,
        None,
        None,
        &ctx.actor(),
        "route.optimize_requested",
        json!({}),
        false,
    )
    .await?;
    admission.commit().await?;
    let mut tx = state.db.begin().await?;
    sqlx::query("SET LOCAL lock_timeout = '5s'")
        .execute(&mut *tx)
        .await?;
    sqlx::query("SET LOCAL statement_timeout = '30s'")
        .execute(&mut *tx)
        .await?;
    // Workspace lock serializes optimizers. Route/stop/order/item locks protect
    // against edits during the bounded HTTP call. Any DB deadlock rolls back.
    let workspace: Value = sqlx::query_scalar(
        "SELECT to_jsonb(w.*) FROM dl_workspaces w WHERE id=$1 AND deleted_at IS NULL FOR UPDATE",
    )
    .bind(&ctx.workspace_id)
    .fetch_one(&mut *tx)
    .await?;
    let trucks: Vec<Value>=sqlx::query_scalar("SELECT to_jsonb(t.*) FROM dl_trucks t WHERE workspace_id=$1 AND active AND ($2::text[] IS NULL OR id=ANY($2)) ORDER BY id FOR UPDATE").bind(&ctx.workspace_id).bind(&input.truck_ids).fetch_all(&mut *tx).await?;
    if trucks.is_empty()
        || trucks.len() > 100
        || input
            .truck_ids
            .as_ref()
            .is_some_and(|ids| ids.len() != trucks.len())
    {
        return Err(DlError::bad("Select active trucks in this workspace."));
    }
    let ids: Vec<String> = trucks
        .iter()
        .filter_map(|t| s(t, "id").map(str::to_string))
        .collect();
    let old: Vec<Value>=sqlx::query_scalar("SELECT to_jsonb(r.*) FROM dl_routes r WHERE workspace_id=$1 AND date=$2 ORDER BY id FOR UPDATE").bind(&ctx.workspace_id).bind(input.date).fetch_all(&mut *tx).await?;
    let selected: Vec<&Value> = old
        .iter()
        .filter(|r| s(r, "truck_id").is_some_and(|id| ids.iter().any(|i| i == id)))
        .collect();
    if selected
        .iter()
        .any(|r| !matches!(s(r, "status"), Some("draft" | "published")))
    {
        return Err(conflict());
    }
    let stops: Vec<Value>=sqlx::query_scalar("SELECT to_jsonb(st.*) || jsonb_build_object('truck_id',r.truck_id) FROM dl_stops st JOIN dl_routes r ON r.id=st.route_id WHERE r.workspace_id=$1 AND r.date=$2 ORDER BY r.truck_id,st.seq,st.id FOR UPDATE OF st").bind(&ctx.workspace_id).bind(input.date).fetch_all(&mut *tx).await?;
    let selected_stops: Vec<Value> = stops
        .iter()
        .filter(|st| s(st, "truck_id").is_some_and(|id| ids.iter().any(|i| i == id)))
        .cloned()
        .collect();
    if selected_stops
        .iter()
        .any(|st| s(st, "status") != Some("pending"))
    {
        return Err(conflict());
    }
    let orders: Vec<Value>=sqlx::query_scalar("SELECT to_jsonb(o.*) || jsonb_build_object('type_key',split_part(t.key,'__',1)) FROM dl_orders o JOIN dl_order_types t ON t.id=o.type_id AND t.workspace_id=o.workspace_id WHERE o.workspace_id=$1 AND o.booked_date=$2 AND o.status='booked' AND (o.truck_id IS NULL OR o.truck_id=ANY($3)) ORDER BY o.id FOR UPDATE OF o,t").bind(&ctx.workspace_id).bind(input.date).bind(&ids).fetch_all(&mut *tx).await?;
    let mut prepared = Vec::new();
    for mut order in orders {
        // Exclude an order scheduled on an unselected truck, even if its
        // denormalized truck_id was not set by a previous writer.
        if stops.iter().any(|st| {
            s(st, "order_id") == s(&order, "id")
                && !selected_stops.iter().any(|x| x["id"] == st["id"])
        }) {
            continue;
        }
        let items: Vec<Value>=sqlx::query_scalar("SELECT to_jsonb(i.*) FROM dl_items i WHERE order_id=$1 ORDER BY position,id FOR UPDATE").bind(s(&order,"id")).fetch_all(&mut *tx).await?;
        order["items"] = json!(items);
        if s(&order, "pickup_location") == Some("store")
            || (s(&order, "type_key") == Some("transfer")
                && !order["store_id"].is_null()
                && s(&order, "pickup_location").is_none())
        {
            order["store"] = sqlx::query_scalar::<_, Value>(
                "SELECT to_jsonb(st.*) FROM dl_stores st WHERE id=$1 AND workspace_id=$2 FOR SHARE",
            )
            .bind(s(&order, "store_id"))
            .bind(&ctx.workspace_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| DlError::bad("Pickup store is missing."))?;
        }
        prepared.push(order);
    }
    if prepared.len() > 200 {
        return Err(DlError::bad("Optimize at most 200 orders at a time."));
    }
    // Never drop a locked stop or a pending stop belonging to an order that has
    // progressed beyond booked. Resume it manually rather than reset history.
    if selected_stops
        .iter()
        .any(|st| !prepared.iter().any(|o| s(o, "id") == s(st, "order_id")))
    {
        return Err(conflict());
    }
    let mut problem = build(
        &workspace,
        trucks,
        &prepared,
        &selected_stops,
        input.date,
        tz,
        input.keep_locked,
    )?;
    let answer = if problem.tasks.is_empty() {
        json!({"code":0,"routes":[],"unassigned":[],"summary":{}})
    } else {
        // Both HTTP calls, including response reads, share one 20-second budget.
        tokio::time::timeout(
            Duration::from_secs(20),
            solve_grouped(&mut problem, &url, token.as_deref()),
        )
        .await
        .map_err(|_| failed("timeout"))??
    };
    let (mut plans, unassigned) = map_solution(&problem, &answer)?;
    // Empty/fully-unassigned vehicles must replace stale pending plans too.
    for v in 0..problem.trucks.len() {
        if !plans.iter().any(|p| p.vehicle == v) {
            plans.push(Planned {
                vehicle: v,
                steps: vec![],
                solution: json!({"steps":[],"summary":answer["summary"]}),
                suggestions: vec![],
            });
        }
    }
    // Validate all civil timestamps before mutating rows.
    for p in &plans {
        for (_, arrival, _) in &p.steps {
            timestamp(input.date, *arrival, tz)?;
        }
    }
    // Keep stop ids, photos and history on same-route updates; moving an order
    // only removes its pending old stop after all solver validation succeeds.
    let mut assigned = BTreeMap::<String, String>::new();
    for p in &plans {
        for (id, _, _) in &p.steps {
            assigned.insert(
                problem.tasks[id].order.clone(),
                s(&problem.trucks[p.vehicle], "id")
                    .unwrap_or_default()
                    .into(),
            );
        }
    }
    let mut result = Vec::new();
    let mut emits = Vec::new();
    let mut max_revision = 0i32;
    for p in plans {
        let truck = s(&problem.trucks[p.vehicle], "id").ok_or_else(DlError::internal)?;
        let route_id = selected
            .iter()
            .find(|r| s(r, "truck_id") == Some(truck))
            .and_then(|r| s(r, "id"))
            .map(str::to_string)
            .unwrap_or_else(|| new_id("dlrt_"));
        sqlx::query("INSERT INTO dl_routes (id,workspace_id,date,truck_id,created_by,revision) VALUES ($1,$2,$3,$4,$5,0) ON CONFLICT (workspace_id,date,truck_id) DO NOTHING").bind(&route_id).bind(&ctx.workspace_id).bind(input.date).bind(truck).bind(ctx.actor()).execute(&mut *tx).await?;
        // Preserve the preceding solution even if it came from a manual edit.
        sqlx::query("INSERT INTO dl_route_revisions (route_id,revision,vroom_solution,created_by) SELECT id,revision,vroom_solution,$2 FROM dl_routes WHERE id=$1 AND revision>0 ON CONFLICT DO NOTHING").bind(&route_id).bind(ctx.actor()).execute(&mut *tx).await?;
        let keep_orders: Vec<String> = p
            .steps
            .iter()
            .map(|(id, _, _)| problem.tasks[id].order.clone())
            .collect();
        sqlx::query("DELETE FROM dl_stops WHERE route_id=$1 AND status='pending' AND NOT (order_id=ANY($2))").bind(&route_id).bind(&keep_orders).execute(&mut *tx).await?;
        // Delete obsolete kinds too (e.g. a removal item was removed).
        let expected: Vec<String> = p
            .steps
            .iter()
            .map(|(id, _, _)| format!("{}:{}", problem.tasks[id].order, problem.tasks[id].kind))
            .collect();
        sqlx::query("DELETE FROM dl_stops WHERE route_id=$1 AND status='pending' AND NOT ((order_id || ':' || kind)=ANY($2))").bind(&route_id).bind(expected).execute(&mut *tx).await?;
        let route: Value=sqlx::query_scalar("UPDATE dl_routes r SET revision=revision+1,vroom_request=$2,vroom_solution=$3,optimized_at=now() WHERE id=$1 RETURNING to_jsonb(r.*)-'vroom_request'").bind(&route_id).bind(&problem.request).bind(&p.solution).fetch_one(&mut *tx).await?;
        let revision = route["revision"].as_i64().ok_or_else(DlError::internal)? as i32;
        max_revision = max_revision.max(revision);
        let mut output_stops = Vec::new();
        for (seq, (id, arrival, service)) in p.steps.iter().enumerate() {
            let task = &problem.tasks[id];
            let eta = timestamp(input.date, *arrival, tz)?;
            let (a, b) = match task.window {
                Some((a, b)) => (
                    Some(timestamp(input.date, a, tz)?),
                    Some(timestamp(input.date, b, tz)?),
                ),
                None => (None, None),
            };
            let locked = input.keep_locked && problem.pinned.contains_key(id);
            let stop: Value=sqlx::query_scalar("INSERT INTO dl_stops AS st (id,route_id,order_id,kind,seq,eta,planned_duration_s,window_start,window_end,locked,revision) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11) ON CONFLICT (route_id,order_id,kind) DO UPDATE SET seq=EXCLUDED.seq,eta=EXCLUDED.eta,planned_duration_s=EXCLUDED.planned_duration_s,window_start=EXCLUDED.window_start,window_end=EXCLUDED.window_end,locked=EXCLUDED.locked,revision=st.revision+1 RETURNING to_jsonb(st.*)").bind(new_id("dlsp_")).bind(&route_id).bind(&task.order).bind(task.kind).bind((seq+1) as i32).bind(eta).bind(*service as i32).bind(a).bind(b).bind(locked).bind(revision).fetch_one(&mut *tx).await?;
            let mut stop = stop;
            stop["late_by_s"] = json!(task
                .window
                .map(|(_, end)| (*arrival - end).max(0))
                .unwrap_or(0));
            output_stops.push(stop);
        }
        sqlx::query("INSERT INTO dl_route_revisions (route_id,revision,vroom_solution,created_by) VALUES ($1,$2,$3,$4)").bind(&route_id).bind(revision).bind(&p.solution).bind(ctx.actor()).execute(&mut *tx).await?;
        let event = log_event(
            &mut tx,
            &ctx.workspace_id,
            None,
            Some(&route_id),
            &ctx.actor(),
            "route.optimized",
            json!({"revision":revision}),
            false,
        )
        .await?;
        emits.push(Emit{name:"delivery.route.updated",data:json!({"workspace_id":ctx.workspace_id,"route_id":route_id,"date":input.date,"truck_id":truck,"revision":revision,"status":route["status"]}),row_id:event.to_string(),drivers:Some(route["driver_ids"].as_array().into_iter().flatten().filter_map(|v|v.as_str().map(str::to_string)).collect())});
        let mut route = route;
        route["stops"] = json!(output_stops);
        route["dump_run_suggestions"] = json!(p.suggestions);
        result.push(route);
    }
    // Keep the board's assignment in sync, including newly unassigned orders.
    for order in &prepared {
        let id = s(order, "id").ok_or_else(DlError::internal)?;
        sqlx::query("UPDATE dl_orders SET truck_id=$3,revision=revision+1,updated_at=now() WHERE id=$1 AND workspace_id=$2").bind(id).bind(&ctx.workspace_id).bind(assigned.get(id)).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    fire(&state.db, &ctx.workspace_id, emits);
    Ok(Json(
        json!({"routes":result,"unassigned":unassigned,"revision":max_revision}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(locked: bool) -> (Problem, NaiveDate, Tz) {
        let date = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
        let tz = "America/Chicago".parse().unwrap();
        let workspace = json!({"warehouse_lng":-93.1,"warehouse_lat":44.9,"dump_lng":-93.2,"dump_lat":45.0,"day_start_min":480,"day_end_min":1020});
        let trucks = vec![
            json!({"id":"t1","capacity_units":10.25,"skills":["liftgate"]}),
            json!({"id":"t2","capacity_units":20,"skills":[]}),
        ];
        let orders: Vec<Value>=(1..=3).map(|i|json!({"id":format!("o{i}"),"type_key":"delivery","lng":-93.0,"lat":45.0,"pickup_location":"warehouse","window_start":"2026-12-11T09:00:00-06:00","window_end":"2026-12-11T11:00:00-06:00","ready_at":"2026-12-11T08:00:00-06:00","items":[{"qty":1,"size_units":4.5,"is_removal":false}]})).collect();
        let stops = if locked {
            vec![
                json!({"order_id":"o1","kind":"pickup","truck_id":"t1","locked":true,"eta":"2026-12-11T08:00:00-06:00"}),
                json!({"order_id":"o1","kind":"delivery","truck_id":"t1","locked":true,"eta":"2026-12-11T09:00:00-06:00"}),
            ]
        } else {
            vec![]
        };
        (
            build(&workspace, trucks, &orders, &stops, date, tz, true).unwrap(),
            date,
            tz,
        )
    }
    fn step(id: i64, arrival: i64) -> Value {
        let pickup = id % 10 == 1 || id % 10 == 3;
        json!({"id":id,"type":if pickup {"pickup"} else {"delivery"},"arrival":arrival,"service":if pickup {300} else {600},"waiting_time":0,"violations":[]})
    }
    fn solution() -> Value {
        json!({"code":0,"summary":{"distance":1000},"unassigned":[],"routes":[
            {"vehicle":0,"steps":[{"type":"start"},step(11,28800),step(12,32400),step(21,33300),step(22,34200),{"type":"end"}],"geometry":"encoded"},
            {"vehicle":1,"steps":[{"type":"start"},step(31,28800),step(32,32400),{"type":"end"}]}
        ]})
    }
    #[test]
    fn six_stops_two_trucks_builds_windows_capacity_skills_and_locked_steps() {
        let (p, _, _) = fixture(true);
        assert_eq!(p.request["vehicles"][0]["capacity"], json!([1025]));
        assert_eq!(p.request["vehicles"][0]["skills"], json!([1, 2]));
        assert_eq!(p.request["shipments"][0]["skills"], json!([2]));
        assert_eq!(p.request["vehicles"][0]["start"], json!([-93.1, 44.9]));
        assert_eq!(
            p.request["vehicles"][0]["time_window"],
            json!([28800, 61200])
        );
        assert_eq!(
            p.request["shipments"][0]["pickup"]["time_windows"],
            json!([[28800, 61200]])
        );
        assert_eq!(
            p.request["shipments"][0]["delivery"]["time_windows"],
            json!([[32400, 39600]])
        );
        assert_eq!(p.request["shipments"][0]["amount"], json!([450]));
        assert_eq!(
            p.request["vehicles"][0]["steps"][1],
            json!({"id":11,"type":"pickup","service_after":28800,"service_before":28800})
        );
        assert_eq!(p.tasks.len(), 6);
    }
    #[test]
    fn response_maps_truck_ids_sequence_and_local_eta_without_position_assumptions() {
        let (p, date, tz) = fixture(true);
        let mut answer = solution();
        answer["routes"].as_array_mut().unwrap().reverse();
        let (plans, unassigned) = map_solution(&p, &answer).unwrap();
        assert!(unassigned.is_empty());
        let first = plans.iter().find(|v| v.vehicle == 0).unwrap();
        let orders: Vec<(&str, &str)> = first
            .steps
            .iter()
            .map(|(id, _, _)| (p.tasks[id].order.as_str(), p.tasks[id].kind))
            .collect();
        assert_eq!(
            orders,
            vec![
                ("o1", "pickup"),
                ("o1", "delivery"),
                ("o2", "pickup"),
                ("o2", "delivery")
            ]
        );
        assert_eq!(
            timestamp(date, first.steps[1].1, tz).unwrap().to_rfc3339(),
            "2026-12-11T15:00:00+00:00"
        );
        assert_eq!(first.solution["summary"]["distance"], 1000);
    }
    #[test]
    fn malformed_partial_duplicate_overloaded_or_moved_lock_answers_are_rejected() {
        let (p, _, _) = fixture(true);
        let mut missing = solution();
        missing["routes"][0]["steps"]
            .as_array_mut()
            .unwrap()
            .remove(2);
        assert!(map_solution(&p, &missing).is_err());
        let mut duplicate = solution();
        duplicate["routes"][1]["steps"][1] = step(11, 28800);
        assert!(map_solution(&p, &duplicate).is_err());
        let mut moved = solution();
        moved["routes"][0]["vehicle"] = json!(1);
        moved["routes"][1]["vehicle"] = json!(0);
        assert!(map_solution(&p, &moved).is_err());
        let mut late_lock = solution();
        late_lock["routes"][0]["steps"][2]["arrival"] = json!(32460);
        assert!(map_solution(&p, &late_lock).is_err());
        let (mut tiny, _, _) = fixture(false);
        tiny.trucks[0]["capacity_units"] = json!(1);
        assert!(map_solution(&tiny, &solution()).is_err());
        let mut unknown = solution();
        unknown["routes"][0]["steps"][1]["id"] = json!(999);
        assert!(map_solution(&p, &unknown).is_err());
    }
    #[test]
    fn unassigned_shipment_leaves_the_whole_order_unscheduled() {
        let (p, _, _) = fixture(true);
        let mut answer = solution();
        answer["routes"].as_array_mut().unwrap().pop();
        answer["unassigned"] = json!([{"id":31,"type":"pickup"},{"id":32,"type":"delivery"}]);
        let (_, out) = map_solution(&p, &answer).unwrap();
        assert_eq!(out,json!([{"order_id":"o3","kind":"pickup","reason":"unknown"},{"order_id":"o3","kind":"delivery","reason":"unknown"}]).as_array().unwrap().clone());
    }
    #[test]
    fn removals_add_customer_load_until_dump_and_suggest_dump_above_85_percent() {
        let (mut p, _, _) = fixture(false);
        p.tasks.insert(
            13,
            Task {
                order: "o1".into(),
                kind: "removal",
                step_type: "pickup",
                amount: 900,
                service: 0,
                window: Some((32400, 39600)),
            },
        );
        p.tasks.insert(
            14,
            Task {
                order: "o1".into(),
                kind: "dump",
                step_type: "delivery",
                amount: 900,
                service: 300,
                window: None,
            },
        );
        let mut a = solution();
        a["routes"][0]["steps"] = json!([{"type":"start"},step(11,28800),step(12,32400),{"id":13,"type":"pickup","arrival":33000,"service":0},{"id":14,"type":"delivery","arrival":33300,"service":300},step(21,33600),step(22,34500),{"type":"end"}]);
        let (plans, _) = map_solution(&p, &a).unwrap();
        assert_eq!(plans[0].suggestions[0]["after_kind"], "removal");
        assert_eq!(plans[0].suggestions[0]["used_units"], 9.0);
        let mut bad = a.clone();
        bad["routes"][0]["steps"].as_array_mut().unwrap().swap(2, 3);
        assert!(map_solution(&p, &bad).is_err());
    }
    #[test]
    fn removal_request_uses_second_shipment_and_rejects_missing_sizes() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
        let tz = "America/Chicago".parse().unwrap();
        let workspace = json!({"warehouse_lng":-93.1,"warehouse_lat":44.9,"dump_lng":-93.2,"dump_lat":45.0,"day_start_min":480,"day_end_min":1020});
        let trucks = vec![json!({"id":"t1","capacity_units":10,"skills":[]})];
        let mut order = json!({"id":"o1","type_key":"delivery_removal","lng":-93.0,"lat":45.0,"window_start":"2026-12-11T09:00:00-06:00","window_end":"2026-12-11T11:00:00-06:00","items":[{"qty":1,"size_units":4,"is_removal":false},{"qty":2,"size_units":3,"is_removal":true}]});
        let p = build(
            &workspace,
            trucks.clone(),
            &[order.clone()],
            &[],
            date,
            tz,
            true,
        )
        .unwrap();
        assert_eq!(p.request["shipments"][1]["amount"], json!([600]));
        assert_eq!(
            p.request["shipments"][1]["pickup"]["location"],
            json!([-93.0, 45.0])
        );
        assert_eq!(
            p.request["shipments"][1]["delivery"]["location"],
            json!([-93.2, 45.0])
        );
        assert_eq!(p.tasks[&12].service, 1740);
        order["items"][0]["size_units"] = Value::Null;
        assert!(build(&workspace, trucks, &[order], &[], date, tz, true).is_err());
    }
    #[test]
    fn removal_only_has_customer_pickup_and_dump_without_synthetic_delivery() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
        let tz = "America/Chicago".parse().unwrap();
        let workspace = json!({"warehouse_lng":-93.1,"warehouse_lat":44.9,"dump_lng":-93.2,"dump_lat":45.0,"day_start_min":480,"day_end_min":1020});
        let trucks = vec![json!({"id":"t1","capacity_units":10,"skills":[]})];
        // No pickup location, store, or warehouse-ready time is needed. All
        // listed items are hauled away, including legacy unflagged items.
        let order = json!({"id":"o1","type_key":"removal_only","lng":-93.0,"lat":45.0,"window_start":"2026-12-11T09:00:00-06:00","window_end":"2026-12-11T11:00:00-06:00","items":[{"qty":2,"size_units":3,"is_removal":false}]});
        let p = build(&workspace, trucks, &[order], &[], date, tz, true).unwrap();
        assert_eq!(p.request["shipments"].as_array().unwrap().len(), 1);
        assert_eq!(p.tasks.keys().copied().collect::<Vec<_>>(), vec![13, 14]);
        assert_eq!(
            p.request["shipments"][0]["pickup"]["location"],
            json!([-93.0, 45.0])
        );
        assert_eq!(
            p.request["shipments"][0]["delivery"]["location"],
            json!([-93.2, 45.0])
        );
        assert_eq!(p.request["shipments"][0]["amount"], json!([600]));
        let answer = json!({"code":0,"unassigned":[],"routes":[{"vehicle":0,"steps":[{"type":"start"},{"id":13,"type":"pickup","arrival":32400,"service":1020},{"id":14,"type":"delivery","arrival":34500,"service":300},{"type":"end"}]}]});
        let (plans, _) = map_solution(&p, &answer).unwrap();
        assert_eq!(
            plans[0]
                .steps
                .iter()
                .map(|(id, _, _)| p.tasks[id].kind)
                .collect::<Vec<_>>(),
            vec!["removal", "dump"]
        );
        // Existing S3 public stop-action logic completes these exact kinds.
        assert_eq!(
            super::super::orders::stop_effect("start", "removal", "removal_only", "pending")
                .unwrap()
                .order_to,
            Some("en_route")
        );
        assert_eq!(
            super::super::orders::stop_effect("delivered", "removal", "removal_only", "arrived")
                .unwrap()
                .order_to,
            Some("delivered")
        );
        let dump =
            super::super::orders::stop_effect("delivered", "dump", "removal_only", "arrived")
                .unwrap();
        assert_eq!(dump.stop_status, "done");
        assert_eq!(dump.order_to, None);
    }
    #[test]
    fn transfer_keeps_pickup_handoff_without_live_tracking_actions() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
        let tz = "America/Chicago".parse().unwrap();
        let workspace = json!({"warehouse_lng":-93.1,"warehouse_lat":44.9,"day_start_min":480,"day_end_min":1020});
        let trucks = vec![json!({"id":"t1","capacity_units":10,"skills":[]})];
        let order = json!({"id":"o1","type_key":"transfer","pickup_location":"store","store":{"lng":-93.3,"lat":45.1},"lng":-93.4,"lat":45.2,"window_start":"2026-12-11T09:00:00-06:00","window_end":"2026-12-11T11:00:00-06:00","items":[{"qty":1,"size_units":3,"is_removal":false}]});
        let p = build(&workspace, trucks, &[order], &[], date, tz, true).unwrap();
        assert_eq!(p.tasks.keys().copied().collect::<Vec<_>>(), vec![11, 12]);
        assert_eq!(
            p.request["shipments"][0]["pickup"]["location"],
            json!([-93.3, 45.1])
        );
        assert_eq!(
            p.request["shipments"][0]["delivery"]["location"],
            json!([-93.4, 45.2])
        );
        let answer = json!({"code":0,"unassigned":[],"routes":[{"vehicle":0,"steps":[{"type":"start"},step(11,28800),step(12,32400),{"type":"end"}]}]});
        let (plans, _) = map_solution(&p, &answer).unwrap();
        assert_eq!(
            plans[0]
                .steps
                .iter()
                .map(|(id, _, _)| p.tasks[id].kind)
                .collect::<Vec<_>>(),
            vec!["pickup", "delivery"]
        );
        assert!(
            super::super::orders::stop_effect("start", "delivery", "transfer", "pending").is_err()
        );
        assert_eq!(
            super::super::orders::stop_effect("picked_up", "pickup", "transfer", "pending")
                .unwrap()
                .order_to,
            Some("picked_up")
        );
        assert_eq!(
            super::super::orders::stop_effect("delivered", "delivery", "transfer", "arrived")
                .unwrap()
                .order_to,
            Some("delivered")
        );
    }

    fn grouping_fixture() -> Problem {
        let date = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
        let tz = "America/Chicago".parse().unwrap();
        let workspace = json!({"warehouse_lng":-93.1,"warehouse_lat":44.9,"dump_lng":-93.2,"dump_lat":45.0,"day_start_min":480,"day_end_min":1020});
        let trucks = vec![
            json!({"id":"t1","capacity_units":10,"skills":[]}),
            json!({"id":"t2","capacity_units":10,"skills":[]}),
        ];
        let orders:Vec<Value>=(1..=2).map(|i|json!({"id":format!("o{i}"),"type_key":"delivery_removal","lng":-93.0,"lat":45.0,"window_start":"2026-12-11T09:00:00-06:00","window_end":"2026-12-11T11:00:00-06:00","items":[{"qty":1,"size_units":4,"is_removal":false},{"qty":1,"size_units":8,"is_removal":true}]})).collect();
        build(&workspace, trucks, &orders, &[], date, tz, true).unwrap()
    }
    fn grouped_answer(full: bool) -> Value {
        let routes: Vec<Value> = (0..2)
            .map(|v| {
                let base = (v + 1) * 10;
                let mut steps = vec![
                    json!({"type":"start"}),
                    json!({"id":base+1,"type":"pickup","arrival":28800,"service":300}),
                    json!({"id":base+2,"type":"delivery","arrival":32400,"service":1620}),
                ];
                if full {
                    steps.extend([
                        json!({"id":base+3,"type":"pickup","arrival":34020,"service":0}),
                        json!({"id":base+4,"type":"delivery","arrival":35000,"service":300}),
                    ]);
                }
                steps.push(json!({"type":"end"}));
                json!({"vehicle":v,"steps":steps,"geometry":"polyline"})
            })
            .collect();
        json!({"code":0,"routes":routes,"unassigned":[],"summary":{"distance":100}})
    }
    #[test]
    fn grouping_pins_both_shipments_and_customer_visit_to_normal_assignment() {
        let mut p = grouping_fixture();
        let first = assignment_problem(&p).unwrap();
        assert_eq!(
            first.tasks.keys().copied().collect::<Vec<_>>(),
            vec![11, 12, 21, 22]
        );
        assert_eq!(first.request["shipments"].as_array().unwrap().len(), 2);
        let deferred = pin_groups(&mut p, &first, &grouped_answer(false)).unwrap();
        assert!(deferred.is_empty());
        for (v, base) in [(0usize, 10i64), (1, 20)] {
            let skill = p.request["_delivery"]["grouping"]["truck_skills"][v.to_string()].clone();
            assert!(p.request["vehicles"][v]["skills"]
                .as_array()
                .unwrap()
                .contains(&skill));
            assert!(!p.request["vehicles"][1 - v]["skills"]
                .as_array()
                .unwrap()
                .contains(&skill));
            for shipment in p.request["shipments"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|s| s["pickup"]["id"].as_i64().unwrap() / 10 == base / 10)
            {
                assert!(shipment["skills"].as_array().unwrap().contains(&skill));
            }
            assert_eq!(p.assigned_trucks[&(base + 1)], v);
            assert_eq!(p.assigned_trucks[&(base + 3)], v);
            assert_eq!(p.locked_times[&(base + 2)], 32400);
            assert_eq!(p.locked_times[&(base + 3)], 34020);
        }
        let answer = complete_groups(&p, grouped_answer(true), deferred).unwrap();
        let (plans, out) = map_solution(&p, &answer).unwrap();
        assert!(out.is_empty());
        assert_eq!(
            plans[0].steps.iter().map(|s| s.0).collect::<Vec<_>>(),
            vec![11, 12, 13, 14]
        );
        assert_eq!(
            plans[1].steps.iter().map(|s| s.0).collect::<Vec<_>>(),
            vec![21, 22, 23, 24]
        );
        let loads: Vec<Value> = plans[0].solution["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|step| step["load"].clone())
            .collect();
        assert_eq!(
            loads,
            vec![
                json!([0]),
                json!([400]),
                json!([0]),
                json!([800]),
                json!([0]),
                json!([0])
            ]
        );
    }
    #[test]
    fn partial_group_is_wholly_unassigned_and_split_reversed_or_overloaded_groups_fail() {
        let mut p = grouping_fixture();
        let first = assignment_problem(&p).unwrap();
        pin_groups(&mut p, &first, &grouped_answer(false)).unwrap();
        let mut partial = grouped_answer(true);
        partial["routes"][0]["steps"]
            .as_array_mut()
            .unwrap()
            .drain(3..5);
        partial["unassigned"] = json!([{"id":13,"type":"pickup"},{"id":14,"type":"delivery"}]);
        let complete = complete_groups(&p, partial, vec![]).unwrap();
        let (plans, out) = map_solution(&p, &complete).unwrap();
        assert_eq!(out.len(), 4);
        assert!(plans
            .iter()
            .find(|p| p.vehicle == 0)
            .unwrap()
            .steps
            .is_empty());
        assert!(complete["routes"][0]["geometry"].is_null());
        assert!(complete["summary"].is_null());
        let mut split = grouped_answer(true);
        let removal = split["routes"][0]["steps"]
            .as_array_mut()
            .unwrap()
            .remove(3);
        split["routes"][1]["steps"]
            .as_array_mut()
            .unwrap()
            .insert(3, removal);
        assert!(complete_groups(&p, split, vec![]).is_err());
        let mut reverse = grouped_answer(true);
        reverse["routes"][0]["steps"]
            .as_array_mut()
            .unwrap()
            .swap(2, 3);
        assert!(complete_groups(&p, reverse, vec![]).is_err());
        let mut wrong_time = grouped_answer(true);
        wrong_time["routes"][0]["steps"][3]["arrival"] = json!(34021);
        assert!(complete_groups(&p, wrong_time, vec![]).is_err());
        let mut overloaded = p.clone();
        overloaded.tasks.get_mut(&13).unwrap().amount = 1100;
        overloaded.tasks.get_mut(&14).unwrap().amount = 1100;
        assert!(complete_groups(&overloaded, grouped_answer(true), vec![]).is_err());
    }
    #[test]
    fn assignment_eligibility_accounts_for_removal_size_and_defers_whole_orders() {
        let mut p = grouping_fixture();
        p.trucks[0]["capacity_units"] = json!(5);
        p.request["vehicles"][0]["capacity"] = json!([500]);
        let first = assignment_problem(&p).unwrap();
        let eligibility = first.request["shipments"][0]["skills"][0].clone();
        assert!(!first.request["vehicles"][0]["skills"]
            .as_array()
            .unwrap()
            .contains(&eligibility));
        assert!(first.request["vehicles"][1]["skills"]
            .as_array()
            .unwrap()
            .contains(&eligibility));
        let mut first_answer = grouped_answer(false);
        first_answer["routes"].as_array_mut().unwrap().remove(0);
        first_answer["unassigned"] = json!([{"id":11,"type":"pickup"},{"id":12,"type":"delivery"}]);
        let deferred = pin_groups(&mut p, &first, &first_answer).unwrap();
        assert_eq!(deferred.len(), 4);
        assert_eq!(p.request["shipments"].as_array().unwrap().len(), 2);
        let mut second = grouped_answer(true);
        second["routes"].as_array_mut().unwrap().remove(0);
        let complete = complete_groups(&p, second, deferred).unwrap();
        assert_eq!(map_solution(&p, &complete).unwrap().1.len(), 4);
    }
    #[test]
    fn transfer_without_destination_reports_missing_fields_instead_of_origin_handoff() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 11).unwrap();
        let tz = "America/Chicago".parse().unwrap();
        let workspace = json!({"warehouse_lng":-93.1,"warehouse_lat":44.9,"day_start_min":480,"day_end_min":1020});
        let trucks = vec![json!({"id":"t1","capacity_units":10,"skills":[]})];
        let order = json!({"id":"o1","type_key":"transfer","pickup_location":"store","store":{"lng":-93.3,"lat":45.1},"window_start":"2026-12-11T09:00:00-06:00","window_end":"2026-12-11T11:00:00-06:00","items":[{"qty":1,"size_units":3,"is_removal":false}]});
        let error = build(
            &workspace,
            trucks.clone(),
            &[order.clone()],
            &[],
            date,
            tz,
            true,
        )
        .err()
        .unwrap();
        assert_eq!(error.status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error.code, "missing_fields");
        assert_eq!(error.extra.unwrap()["fields"], json!(["lat", "lng"]));
        let mut partial = order;
        partial["lat"] = json!(45.2);
        let error = build(&workspace, trucks, &[partial], &[], date, tz, true)
            .err()
            .unwrap();
        assert_eq!(error.extra.unwrap()["fields"], json!(["lng"]));
    }
    #[tokio::test]
    async fn grouped_http_edge_uses_two_bounded_passes_without_independent_visit_assignment() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        let mock = move |Json(body): Json<Value>| {
            let counter = counter.clone();
            async move {
                let pass = counter.fetch_add(1, Ordering::SeqCst);
                assert!(body.get("_delivery").is_none());
                if pass == 0 {
                    assert_eq!(body["shipments"].as_array().unwrap().len(), 2);
                    Json(grouped_answer(false))
                } else {
                    assert_eq!(pass, 1);
                    assert_eq!(body["shipments"].as_array().unwrap().len(), 4);
                    assert_eq!(
                        body["shipments"][1]["pickup"]["time_windows"],
                        json!([[34020, 34020]])
                    );
                    Json(grouped_answer(true))
                }
            }
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            axum::serve(listener, Router::new().route("/", post(mock)))
                .await
                .unwrap()
        });
        let mut p = grouping_fixture();
        let result = tokio::time::timeout(
            Duration::from_secs(20),
            solve_grouped(&mut p, &format!("http://{addr}"), None),
        )
        .await;
        task.abort();
        let _ = task.await;
        let answer = result.unwrap().unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert!(map_solution(&p, &answer).is_ok());
    }
    #[tokio::test]
    async fn http_edge_posts_only_solver_fields_and_checks_status_and_json() {
        let (p, _, _) = fixture(true);
        async fn mock(headers: HeaderMap, Json(body): Json<Value>) -> Json<Value> {
            assert_eq!(headers.get("authorization").unwrap(), "Bearer test-only");
            assert!(body.get("_delivery").is_none());
            assert_eq!(body["shipments"].as_array().unwrap().len(), 3);
            Json(solution())
        }
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            axum::serve(listener, Router::new().route("/", post(mock)))
                .await
                .unwrap()
        });
        let answer = solve(&p, &format!("http://{addr}"), Some("test-only")).await;
        task.abort();
        let _ = task.await;
        assert!(map_solution(&p, &answer.unwrap()).is_ok());
    }
}
