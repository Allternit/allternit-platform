"""No network fallback. Synthetic estimates can never establish road feasibility."""
import json
import math
import urllib.request
from urllib.parse import urlparse

from .contracts import Matrix


def synthetic_matrix(nodes):
    distances = []
    for _, a in nodes:
        row = []
        for _, b in nodes:
            if None in (a.latitude, a.longitude, b.latitude, b.longitude):
                raise ValueError("coordinates are required for the synthetic matrix")
            lat1, lat2 = math.radians(a.latitude), math.radians(b.latitude)
            dlat, dlon = lat2 - lat1, math.radians(b.longitude - a.longitude)
            arc = math.sin(dlat / 2) ** 2 + math.cos(lat1) * math.cos(lat2) * math.sin(dlon / 2) ** 2
            row.append(round(6371000 * 2 * math.asin(min(1, math.sqrt(arc))) * 1.25))
        distances.append(row)
    return Matrix(node_ids=[n for n, _ in nodes], distance_m=distances,
                  duration_seconds=[[math.ceil(d / 20) for d in row] for row in distances],
                  toll_cents=[[0] * len(nodes) for _ in nodes], kind="synthetic", map_version="synthetic-haversine-1")


class Valhalla:
    def __init__(self, base_url, map_version):
        parsed = urlparse(base_url)
        if parsed.scheme != "http" or parsed.hostname not in ("127.0.0.1", "localhost", "::1") or parsed.username or parsed.password:
            raise ValueError("Valhalla must be an operator-configured loopback HTTP endpoint")
        self.base_url, self.map_version = base_url.rstrip("/"), map_version

    def matrix(self, nodes, vehicle):
        if None in (vehicle.exterior_length_mm, vehicle.exterior_width_mm, vehicle.exterior_height_mm, vehicle.gvwr_g):
            raise ValueError("Valhalla requires verified exterior vehicle measurements")
        if any(None in (stop.latitude, stop.longitude) for _, stop in nodes):
            raise ValueError("all road matrix locations require coordinates")
        locations = [dict(lat=stop.latitude, lon=stop.longitude) for _, stop in nodes]
        payload = dict(sources=locations, targets=locations, costing="truck", units="kilometers",
                       costing_options=dict(truck=dict(height=vehicle.exterior_height_mm / 1000,
                           width=vehicle.exterior_width_mm / 1000, length=vehicle.exterior_length_mm / 1000,
                           weight=vehicle.gvwr_g / 1000000)))
        request = urllib.request.Request(self.base_url + "/sources_to_targets", data=json.dumps(payload).encode(),
                                         headers={"Content-Type": "application/json"})
        class NoRedirect(urllib.request.HTTPRedirectHandler):
            def redirect_request(self, *args, **kwargs):
                raise ValueError("Valhalla redirect rejected")
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect())
        try:
            with opener.open(request, timeout=10) as response:
                raw = response.read(4 * 1024 * 1024 + 1)
            if len(raw) > 4 * 1024 * 1024:
                raise ValueError("road matrix response exceeds limit")
            result = json.loads(raw)["sources_to_targets"]
            size = len(nodes)
            if len(result) != size or any(len(row) != size for row in result):
                raise ValueError("unexpected road matrix shape")
            distance, duration = [], []
            for i, row in enumerate(result):
                ds, ts = [], []
                for j, cell in enumerate(row):
                    if cell.get("from_index") != i or cell.get("to_index") != j or cell.get("distance") is None or cell.get("time") is None:
                        raise ValueError("road matrix contains unreachable or mismatched nodes")
                    ds.append(round(cell["distance"] * 1000))
                    ts.append(math.ceil(cell["time"]))
                distance.append(ds)
                duration.append(ts)
            return Matrix(node_ids=[n for n, _ in nodes], distance_m=distance, duration_seconds=duration,
                          toll_cents=[[0] * size for _ in nodes], kind="valhalla", map_version=self.map_version,
                          restrictions_verified=False)
        except (OSError, KeyError, TypeError, json.JSONDecodeError) as exc:
            raise ValueError("local road matrix unavailable; no synthetic fallback was used") from exc
