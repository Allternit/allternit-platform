"""Read-only manual review of two pinned RitOnchain/awesome-free-ai-apis revisions.

Upstream code MIT, data CC BY 4.0 (https://creativecommons.org/licenses/by/4.0/).
Output normalizes order, highlights differences and checks the reviewed allowlist.
Nothing is written to the product registry.
"""
import argparse
import difflib
import json
from pathlib import Path
import re
import urllib.request

SOURCE = "RitOnchain/awesome-free-ai-apis"
BASELINE = "be44c5d654178be46d5e28854ef7d224fa5e30d1"
REGISTRY = Path(__file__).resolve().parents[1] / "cmd/allternit-cloud-api/src/services/zero_cost/free_reviews.json"


def snapshot(rev):
    if not re.fullmatch("[a-f0-9]{40}", rev):
        raise ValueError("Expected a full commit SHA")
    result = {}
    for name in ("providers", "models", "changes", "ended"):
        url = f"https://raw.githubusercontent.com/{SOURCE}/{rev}/data/{name}.json"
        with urllib.request.urlopen(url, timeout=30) as response:
            rows = json.loads(response.read(10_000_001))
        if not isinstance(rows, list) or not rows or not all(isinstance(row, dict) for row in rows):
            raise ValueError(f"Review schema change in {name}")
        result[name] = rows
    return result


def lines(rows):
    return sorted(json.dumps(row, sort_keys=True) for row in rows)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("revision")
    parser.add_argument("--previous", default=BASELINE)
    args = parser.parse_args()
    old = snapshot(args.previous)
    new = snapshot(args.revision) if args.revision != args.previous else old
    print(f"Adapted from https://github.com/{SOURCE}/tree/{args.revision}/data")
    print("Data CC BY 4.0 https://creativecommons.org/licenses/by/4.0/ · code MIT")
    for name, rows in new.items():
        print(name, len(rows))
        for line in difflib.unified_diff(lines(old[name]), lines(rows), args.previous, args.revision, n=0, lineterm=""):
            print(line)
    providers = {row["id"]: row for row in new["providers"]}
    models = {(row.get("provider"), row.get("id")) for row in new["models"]}
    ended = {row["name"].casefold() for row in new["ended"]}
    reviews = json.loads(REGISTRY.read_text())
    for review in reviews:
        pid = review["provider"]
        if (pid, review["model"]) not in models or pid not in providers or providers[pid]["name"].casefold() in ended:
            print("QUARANTINE pending verification", json.dumps([pid, review["model"]]))
    for pid in ("openrouter", "groq", "google-ai-studio"):
        current = providers.get(pid, {})
        print("REVIEW", pid, json.dumps([current.get(k) for k in ("tier", "rate_limit", "quota", "terms")]))
    print("Review official terms and prices independently. All unapproved entries remain blocked.")


if __name__ == "__main__":
    main()
