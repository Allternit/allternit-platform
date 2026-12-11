"""One native solve per process. stdout is JSON; native teardown diagnostics stay on stderr."""
import json
import sys


def solve(data):
    from packingsolver import boxstacks as b
    from .contracts import Vehicle, Shipment, CargoPlacement
    from .validation import dimensions
    vehicle = Vehicle.model_validate(data["vehicle"])
    shipments = {k: Shipment.model_validate(v) for k, v in data["shipments"].items()}
    fixed = [CargoPlacement.model_validate(p) for p in data["fixed"]]
    fixed_keys = {(p.shipment_id, p.piece_id) for p in fixed}
    cargo = vehicle.cargo
    if not cargo or cargo.x_mm or cargo.y_mm or cargo.z_mm:
        return dict(error="packing requires a zero-origin cargo box")
    ib = b.InstanceBuilder()
    ib.set_objective(b.Objective.Knapsack)
    ib.set_unloading_constraint(b.UnloadingConstraint.IncreasingX)
    bin_id = ib.add_bin_type(cargo.length_mm, cargo.width_mm, cargo.height_mm,
                             maximum_weight=(vehicle.payload_g or 0) / 1000)
    for obstacle in vehicle.obstacles or []:
        ib.add_defect(bin_id, obstacle.x_mm, obstacle.y_mm, obstacle.length_mm, obstacle.width_mm)
    if vehicle.door_width_mm and vehicle.door_width_mm < cargo.width_mm:
        margin = (cargo.width_mm - vehicle.door_width_mm + 1) // 2
        ib.add_defect(bin_id, 0, 0, cargo.length_mm, margin)
        ib.add_defect(bin_id, 0, cargo.width_mm - margin, cargo.length_mm, margin)
    for p in fixed:
        piece = next(x for x in shipments[p.shipment_id].pieces if x.id == p.piece_id)
        length, width, _ = dimensions(piece, p.orientation)
        ib.add_defect(bin_id, p.x_mm, p.y_mm, length, width)
    metadata = []
    for shipment_id, shipment in shipments.items():
        for piece in shipment.pieces:
            if (shipment_id, piece.id) in fixed_keys:
                continue
            allowed = [o for o in (piece.orientations or []) if o in ("LWH", "WLH")]
            if not allowed or any(x is None for x in (piece.length_mm, piece.width_mm, piece.height_mm, piece.mass_g)):
                return dict(error="packing requires known dimensions/mass and upright LWH/WLH orientations")
            base = allowed[0]
            length, width, height = dimensions(piece, base)
            rotations = [b.Rotation.XYZ] + ([b.Rotation.YXZ] if len(allowed) > 1 else [])
            index = len(metadata)
            ib.add_item_type(length, width, height, weight=piece.mass_g / 1000,
                             group_id=data["delivery_rank"][shipment_id], stackability_id=index,
                             copies=1, maximum_stackability=1, rotations=rotations)
            metadata.append((shipment_id, piece, base, length, width))
    if not metadata:
        return dict(placements=[p.model_dump(mode="json") for p in fixed], native_warnings=False)
    if len(metadata) > 80:
        return dict(error="packing request exceeds 80 new pieces")
    params = b.OptimizeParameters()
    params.time_limit = 2
    params.verbosity_level = 0
    result = b.optimize(ib.build(), params).solution
    if result.number_of_items() != len(metadata) or not result.feasible():
        return dict(error="no complete floor arrangement found within the packing budget; not proof of infeasibility")
    placements = [p.model_dump(mode="json") for p in fixed]
    for bi in range(result.number_of_different_bins()):
        for stack in result.bin(bi).stacks:
            for item in stack.items:
                shipment_id, piece, base, length, width = metadata[item.item_type_id]
                orientation = base if stack.x_end - stack.x_start == length else ("WLH" if base == "LWH" else "LWH")
                p = CargoPlacement(piece_id=piece.id, shipment_id=shipment_id, stop_id=shipment_id + "/pickup",
                    x_mm=stack.x_start, y_mm=stack.y_start, z_mm=item.z_start, orientation=orientation,
                    support="floor", unload_sequence=data["delivery_rank"][shipment_id],
                    instructions=f"Place on floor at x={stack.x_start}, y={stack.y_start} mm; orientation {orientation}. Verify cargo and securement.")
                placements.append(p.model_dump(mode="json"))
    return dict(placements=placements)


if __name__ == "__main__":
    try:
        print(json.dumps(solve(json.load(sys.stdin))))
    except Exception:
        print(json.dumps(dict(error="native cargo solver failed; no placement was accepted")))
