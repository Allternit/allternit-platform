#!/usr/bin/env python3
"""Check every fixture against agent-rooms.schema.json. Needs the `jsonschema` package."""
import json, pathlib, sys
from jsonschema import Draft202012Validator

here = pathlib.Path(__file__).parent
schema = json.loads((here / "agent-rooms.schema.json").read_text())
Draft202012Validator.check_schema(schema)


def errors(name, body):
    if name not in schema["$defs"]:
        return [f"no such definition {name}"]
    v = Draft202012Validator({"$ref": f"#/$defs/{name}", "$defs": schema["$defs"]})
    return [f"{e.json_path}: {e.message}" for e in v.iter_errors(body)]


bad, seen, checked = [], set(), 0
files = sorted((here / "fixtures").glob("*.json"))
for f in files:
    fx = json.loads(f.read_text())
    for side in ("request", "response"):
        if side in fx:
            checked += 1
            bad += [f"{f.name} {side} {e}" for e in errors(fx[side]["schema"], fx[side]["body"])]
    body = fx.get("response", {}).get("body", {})
    for r in body.get("receipts", []) + body.get("messages", []):
        seen.add((r["state"], r["stage"]))

for case in json.loads((here / "invalid.json").read_text())["invalid"]:
    checked += 1
    if not errors(case["schema"], case["body"]):
        bad.append(f"invalid.json '{case['name']}' was accepted")

defs = schema["$defs"]
bad += [f"no fixture shows state {s}" for s in defs["State"]["enum"] if s not in {a for a, _ in seen}]
bad += [f"no fixture shows queued at stage {s}" for s in defs["Stage"]["enum"] if ("queued", s) not in seen]

print("\n".join(bad) if bad else f"ok: {len(files)} fixtures, {checked} bodies checked")
sys.exit(1 if bad else 0)
