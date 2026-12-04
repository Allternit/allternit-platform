#!/usr/bin/env python3
"""Generate catalog/catalog.json and catalog/.claude-plugin/marketplace.json from catalog/plugins/*.

Usage:
  python3 catalog/scripts/build_catalog.py           # write both files
  python3 catalog/scripts/build_catalog.py --check   # exit 1 if either file is stale
  python3 catalog/scripts/build_catalog.py --root <dir> --out <file>

marketplace.json makes the catalog folder a Gizzi directory marketplace named
"allternit" (one entry per plugin, source "./plugins/<id>").

catalog.json is generated, never hand-edited. Plugins are sorted by id, their
skills, commands and agents by name. Descriptions come from each file's
frontmatter. The file has no timestamp, so it only changes when content does.
Python 3 standard library only.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import catalog_lib as lib  # noqa: E402


def build(root: Path) -> tuple[dict | None, list[str]]:
    errors: list[str] = []
    plugins = []
    for pdir in lib.plugin_dirs(root):
        manifest, err = lib.read_manifest(pdir)
        if err:
            errors.append(f"{pdir.name}: {err}")
            continue
        plugins.append(lib.build_entry(pdir, manifest))
    plugins.sort(key=lambda p: str(p.get("id")))
    catalog = {
        "schemaVersion": 1,
        "generatedBy": "catalog/scripts/build_catalog.py",
        "counts": {
            "plugins": len(plugins),
            "skills": sum(p["counts"]["skills"] for p in plugins),
            "commands": sum(p["counts"]["commands"] for p in plugins),
            "agents": sum(p["counts"]["agents"] for p in plugins),
            "defaultOn": sum(1 for p in plugins if p.get("defaultOn") is True),
        },
        "plugins": plugins,
    }
    schema = lib.load_schema()
    for problem in lib.validate(catalog, schema["$defs"]["catalog"], schema):
        errors.append(f"catalog.json would not match the schema: {problem} (run check_catalog.py for the cause)")
    return (None if errors else catalog), errors


def build_marketplace(catalog: dict) -> tuple[dict, list[str]]:
    marketplace = lib.build_marketplace(catalog["plugins"])
    schema = lib.load_schema()
    errors = [f"marketplace.json would not match the schema: {p} (run check_catalog.py for the cause)"
              for p in lib.validate(marketplace, schema["$defs"]["marketplace"], schema)]
    return marketplace, errors


def render(catalog: dict) -> str:
    return json.dumps(catalog, indent=2, ensure_ascii=False) + "\n"


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--root", type=Path, default=lib.CATALOG_DIR, help="catalog root holding plugins/")
    ap.add_argument("--out", type=Path, help="output file (default <root>/catalog.json)")
    ap.add_argument("--check", action="store_true", help="exit 1 if the file on disk differs from a fresh build")
    args = ap.parse_args()

    root = args.root.resolve()
    out = (args.out or root / "catalog.json").resolve()
    catalog, errors = build(root)
    if errors:
        for e in errors:
            print(f"FAIL {e}")
        return 1
    marketplace, errors = build_marketplace(catalog)
    if errors:
        for e in errors:
            print(f"FAIL {e}")
        return 1
    market_out = root / lib.MARKETPLACE_REL
    files = [(out, render(catalog)), (market_out, render(marketplace))]
    c = catalog["counts"]
    summary = f"{c['plugins']} plugin(s), {c['skills']} skill(s), {c['commands']} command(s), {c['agents']} agent(s), {c['defaultOn']} on by default"
    if args.check:
        stale = [path for path, text in files if (path.read_text(encoding="utf-8") if path.is_file() else None) != text]
        for path in stale:
            print(f"FAIL {lib.rel(path, root)} is stale or missing: run python3 catalog/scripts/build_catalog.py and commit it.")
        if stale:
            return 1
        print(f"OK: catalog.json and {lib.MARKETPLACE_REL.as_posix()} are current ({summary}).")
        return 0
    for path, text in files:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        print(f"Wrote {path}")
    print(f"({summary}).")
    return 0


if __name__ == "__main__":
    sys.exit(main())
