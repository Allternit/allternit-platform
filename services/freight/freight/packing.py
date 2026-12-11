import json
import subprocess
import sys
from pathlib import Path

from .contracts import CargoPlacement


def pack_route(vehicle, shipments, delivery_rank, fixed=()):
    data = dict(vehicle=vehicle.model_dump(mode="json"),
                shipments={k: v.model_dump(mode="json") for k, v in shipments.items()},
                delivery_rank=delivery_rank, fixed=[p.model_dump(mode="json") for p in fixed])
    try:
        result = subprocess.run([sys.executable, "-m", "freight.packing_worker"],
            input=json.dumps(data), capture_output=True, text=True, timeout=6,
            cwd=Path(__file__).resolve().parents[1])
        output = json.loads(result.stdout)
        if result.returncode or output.get("error"):
            return [], [output.get("error", "cargo worker exited unexpectedly")], bool(result.stderr)
        return [CargoPlacement.model_validate(p) for p in output["placements"]], [], bool(result.stderr)
    except (subprocess.TimeoutExpired, ValueError, KeyError):
        return [], ["cargo worker timed out or returned invalid output"], False
