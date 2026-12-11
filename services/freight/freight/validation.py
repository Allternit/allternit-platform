"""Independent floor-only rigid-vehicle validation. No solver imports."""
from fractions import Fraction

from .contracts import CargoPlacement, Shipment, Vehicle, ValidationFinding


def dimensions(piece, orientation):
    values = {"L": piece.length_mm, "W": piece.width_mm, "H": piece.height_mm}
    return tuple(values[axis] for axis in orientation)


def overlaps(a, b):
    return all(max(a[i], b[i]) < min(a[i] + a[i + 3], b[i] + b[i + 3]) for i in range(3))


def placed_box(piece, placement):
    return (placement.x_mm, placement.y_mm, placement.z_mm, *dimensions(piece, placement.orientation))


def validate_load(vehicle: Vehicle, shipments: dict[str, Shipment], placements: list[CargoPlacement],
                  active: list[str], stop_id=None):
    findings = []
    def fail(code, message, piece_id=None):
        findings.append(ValidationFinding(code=code, message=message, stop_id=stop_id, piece_id=piece_id))
    required = ["cargo", "obstacles", "door_width_mm", "door_height_mm", "front_axle_x_mm", "rear_axle_x_mm",
                "tare_front_g", "tare_rear_g", "front_rating_g", "rear_rating_g", "gvwr_g", "payload_g",
                "floor_rating_g_per_m2"]
    for name in required:
        if getattr(vehicle, name) is None:
            fail("unknown_vehicle", f"Vehicle {name} is unknown")
    if vehicle.securement_verified is not True:
        fail("securement_unknown", "Securement feasibility has not been verified")
    if any(getattr(vehicle, name) is None for name in required):
        return findings, {}
    if vehicle.rear_axle_x_mm <= vehicle.front_axle_x_mm:
        fail("axle_geometry", "Rear axle must be behind front axle")
        return findings, {}
    cargo = vehicle.cargo
    records = {}
    for shipment_id in active:
        shipment = shipments[shipment_id]
        for piece in shipment.pieces:
            key = (shipment_id, piece.id)
            if any(getattr(piece, f) is None for f in ("length_mm", "width_mm", "height_mm", "mass_g", "orientations")):
                fail("unknown_piece", "Piece dimensions, mass or orientation are unknown", piece.id)
                continue
            matches = [p for p in placements if (p.shipment_id, p.piece_id) == key]
            if len(matches) != 1:
                fail("placement_count", "Each onboard piece requires exactly one placement", piece.id)
                continue
            p = matches[0]
            box = placed_box(piece, p)
            if p.orientation not in piece.orientations:
                fail("orientation", "Placement uses a disallowed orientation", piece.id)
            if p.z_mm != cargo.z_mm or p.support != "floor":
                fail("floor_only", "The pilot supports floor placement only", piece.id)
            if any(box[i] < (cargo.x_mm, cargo.y_mm, cargo.z_mm)[i] or
                   box[i] + box[i + 3] > (cargo.x_mm + cargo.length_mm,
                                         cargo.y_mm + cargo.width_mm, cargo.z_mm + cargo.height_mm)[i]
                   for i in range(3)):
                fail("cargo_bounds", "Piece extends outside cargo geometry", piece.id)
            for obstacle in vehicle.obstacles:
                ob = (obstacle.x_mm, obstacle.y_mm, obstacle.z_mm,
                      obstacle.length_mm, obstacle.width_mm, obstacle.height_mm)
                if overlaps(box, ob):
                    fail("obstacle", "Piece intersects a vehicle obstacle", piece.id)
            if Fraction(piece.mass_g * 1000000, box[3] * box[4]) > vehicle.floor_rating_g_per_m2:
                fail("floor_loading", "Piece exceeds the verified floor loading limit", piece.id)
            records[key] = (piece, p, box)
    values = list(records.values())
    for index, (_, p, box) in enumerate(values):
        for _, other, other_box in values[index + 1:]:
            if overlaps(box, other_box):
                fail("overlap", "Onboard pieces overlap", p.piece_id)
    mass = sum(piece.mass_g for piece, _, _ in values)
    rear_added = sum((Fraction(piece.mass_g) *
                      (Fraction(p.x_mm) + Fraction(box[3], 2) - vehicle.front_axle_x_mm) /
                      (vehicle.rear_axle_x_mm - vehicle.front_axle_x_mm)
                      for piece, p, box in values), Fraction(0))
    front = vehicle.tare_front_g + mass - rear_added
    rear = vehicle.tare_rear_g + rear_added
    gross = vehicle.tare_front_g + vehicle.tare_rear_g + mass
    if mass > vehicle.payload_g:
        fail("payload", "Cargo exceeds the measured payload limit")
    if gross > vehicle.gvwr_g:
        fail("gross", "Gross vehicle mass exceeds GVWR")
    if front > vehicle.front_rating_g or front < 0:
        fail("front_axle", "Front axle reaction is outside its rating")
    if rear > vehicle.rear_rating_g or rear < 0:
        fail("rear_axle", "Rear axle reaction is outside its rating")
    return findings, dict(front_axle_g=float(front), rear_axle_g=float(rear), gross_g=gross)


def validate_journey(vehicle, shipments, stops, placements, fixed=()):
    findings = []
    reactions = {}
    by_key = {(p.shipment_id, p.piece_id): p for p in placements}
    for original in fixed:
        p = by_key.get((original.shipment_id, original.piece_id))
        if not p or any(getattr(p, k) != getattr(original, k) for k in ("x_mm", "y_mm", "z_mm", "orientation")):
            findings.append(ValidationFinding(code="fixed_cargo_moved", message="A fixed onboard placement was changed",
                                               piece_id=original.piece_id))
    current = set(stops[0].onboard_after) if stops else set()
    for stop in stops:
        if stop.action in ("pickup", "delivery"):
            selected = [p for p in placements if p.shipment_id == stop.shipment_id]
            selected.sort(key=lambda p: p.x_mm, reverse=stop.action == "delivery")
            present = [p for p in placements if p.shipment_id in current]
            if stop.action == "pickup":
                current.add(stop.shipment_id)
            for p in selected:
                piece = next(x for x in shipments[p.shipment_id].pieces if x.id == p.piece_id)
                if None in dimensions(piece, p.orientation) or not vehicle.cargo:
                    continue
                box = placed_box(piece, p)
                cargo = vehicle.cargo
                if vehicle.door_width_mm is None or vehicle.door_height_mm is None:
                    continue
                door_left = cargo.y_mm + Fraction(cargo.width_mm - vehicle.door_width_mm, 2)
                if box[1] < door_left or box[1] + box[4] > door_left + vehicle.door_width_mm or box[5] > vehicle.door_height_mm:
                    findings.append(ValidationFinding(code="door_aperture", message="Piece does not pass through the rear door",
                                                       stop_id=stop.id, piece_id=p.piece_id))
                path = (box[0], box[1], box[2], cargo.x_mm + cargo.length_mm - box[0], box[4], box[5])
                if stop.action == "delivery":
                    present = [other for other in present if other != p]
                blocked = False
                for other in present:
                    other_piece = next(x for x in shipments[other.shipment_id].pieces if x.id == other.piece_id)
                    if None not in dimensions(other_piece, other.orientation) and overlaps(path, placed_box(other_piece, other)):
                        blocked = True
                for obstacle in vehicle.obstacles or []:
                    if overlaps(path, (obstacle.x_mm, obstacle.y_mm, obstacle.z_mm,
                                       obstacle.length_mm, obstacle.width_mm, obstacle.height_mm)):
                        blocked = True
                if blocked:
                    findings.append(ValidationFinding(code="door_path", message="Straight rear-door loading/unloading path is blocked",
                                                       stop_id=stop.id, piece_id=p.piece_id))
                if stop.action == "pickup":
                    present.append(p)
            if stop.action == "delivery":
                current.discard(stop.shipment_id)
        if current != set(stop.onboard_after):
            findings.append(ValidationFinding(code="cargo_state", message="Onboard manifest differs from stop actions", stop_id=stop.id))
        errors, axle = validate_load(vehicle, shipments, placements, stop.onboard_after, stop.id)
        findings.extend(errors)
        reactions[stop.id] = axle
    return findings, reactions
