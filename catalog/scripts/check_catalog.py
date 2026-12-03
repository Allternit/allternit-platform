#!/usr/bin/env python3
"""Check every plugin in the Allternit catalog against the contract.

Usage:
  python3 catalog/scripts/check_catalog.py                  # all plugins, network + run records
  python3 catalog/scripts/check_catalog.py --plugin <id>    # one plugin folder
  python3 catalog/scripts/check_catalog.py --offline        # skip the MCP URL lookups
  python3 catalog/scripts/check_catalog.py --no-runs        # skip run records (content still in progress)
  python3 catalog/scripts/check_catalog.py --root <dir>     # another catalog root (holds plugins/ and runs/)

Exit 0 when nothing is wrong, 1 with one line per problem otherwise.
Python 3 standard library only. See catalog/README.md for the rules.
"""

from __future__ import annotations

import argparse
import json
import re
import socket
import sys
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import catalog_lib as lib  # noqa: E402

RUN_VERDICTS = {"pass", "fixed"}
RUN_SECTIONS = ("## Prompt", "## Output", "## Verdict")
NET_TIMEOUT = 5.0


class Report:
    def __init__(self) -> None:
        self.lines: list[str] = []
        self.plugins_with_problems: set[str] = set()

    def add(self, plugin: str, where: str, problem: str) -> None:
        self.plugins_with_problems.add(plugin)
        self.lines.append(f"FAIL {plugin}: {where}: {problem}" if where else f"FAIL {plugin}: {problem}")


# ---------------------------------------------------------------- network

_url_cache: dict[str, str | None] = {}


def url_problem(url: str) -> str | None:
    """None when the URL resolves and answers; otherwise a short reason."""
    if url in _url_cache:
        return _url_cache[url]
    reason: str | None = None
    parsed = urllib.parse.urlparse(url)
    host = parsed.hostname
    if not host:
        reason = "has no host"
    else:
        try:
            socket.setdefaulttimeout(NET_TIMEOUT)
            socket.getaddrinfo(host, parsed.port or 443)
        except OSError as e:
            reason = f"host {host} does not resolve ({e})"
    if reason is None:
        status = None
        for method in ("HEAD", "GET"):
            req = urllib.request.Request(url, method=method, headers={"User-Agent": "allternit-catalog-check/1"})
            try:
                with urllib.request.urlopen(req, timeout=NET_TIMEOUT) as resp:
                    status = resp.status
            except urllib.error.HTTPError as e:
                status = e.code
            except Exception as e:  # timeout, TLS, refused
                reason = f"no answer ({type(e).__name__}: {e})"
                break
            if status not in (405, 501):
                break
        if reason is None and status is not None:
            # An MCP endpoint often answers 400/401/403/406 to a bare request; that
            # still proves it is there. 404, 410 and 5xx mean it is not.
            if status in (404, 410) or status >= 500:
                reason = f"answered HTTP {status}"
    _url_cache[url] = reason
    return reason


# ---------------------------------------------------------------- per file kinds

def nonblank_lines(text: str) -> int:
    return sum(1 for line in text.splitlines() if line.strip())


def check_listed(report: Report, pid: str, pdir: Path, kind: str, listed: list, on_disk: list[Path], name_of) -> dict[str, Path]:
    """Compare plugin.json's list of skills/commands/agents with the files on disk."""
    found: dict[str, Path] = {}
    for p in on_disk:
        found[name_of(p)] = p
    seen: set[str] = set()
    for item in listed:
        if not isinstance(item, dict):
            continue
        name, path = item.get("name"), item.get("path")
        if name in seen:
            report.add(pid, lib.MANIFEST_REL.as_posix(), f"{kind} '{name}' is listed twice")
        seen.add(name)
        if path and not (pdir / path).is_file():
            report.add(pid, lib.MANIFEST_REL.as_posix(), f"{kind} '{name}' points to {path}, which does not exist")
        elif name in found and path and lib.rel(found[name], pdir) != path:
            report.add(pid, lib.MANIFEST_REL.as_posix(), f"{kind} '{name}' path should be {lib.rel(found[name], pdir)}")
    for name, p in found.items():
        if name not in seen:
            report.add(pid, lib.rel(p, pdir), f"{kind} '{name}' is on disk but not listed in plugin.json")
    return found


def check_md(report: Report, pid: str, pdir: Path, path: Path, kind: str, need_name: bool, listed_desc: str | None) -> dict:
    where = lib.rel(path, pdir)
    data, problems, text = lib.read_md_entry(path)
    if data is None:
        report.add(pid, where, "no frontmatter (start the file with --- and name/description)")
        return {}
    for p in problems:
        report.add(pid, where, p)
    keys = ("name", "description") if need_name else ("description",)
    for key in keys:
        if not data.get(key, "").strip():
            report.add(pid, where, f"frontmatter is missing '{key}'")
    if listed_desc is not None and data.get("description") and listed_desc != data["description"]:
        report.add(pid, where, "description differs from the one in plugin.json (drop it there or make them equal)")
    return data


# ---------------------------------------------------------------- one plugin

def check_plugin(report: Report, root: Path, pdir: Path, schema: dict, args) -> tuple[str, int]:
    pid = pdir.name
    manifest, err = lib.read_manifest(pdir)
    if err:
        report.add(pid, "", err)
        return pid, 0
    mpath = lib.MANIFEST_REL.as_posix()
    for problem in lib.validate(manifest, schema["$defs"]["plugin"], schema):
        report.add(pid, mpath, problem)

    if manifest.get("id") != pid:
        report.add(pid, mpath, f"id '{manifest.get('id')}' must equal the folder name '{pid}'")
    if manifest.get("name") != manifest.get("id"):
        report.add(pid, mpath, "name must equal id (Gizzi namespaces skills and commands by name; use displayName for the label)")

    # Licence and origin.
    origin = manifest.get("origin")
    if origin == "adapted":
        if manifest.get("author") != lib.ADAPTED_AUTHOR:
            report.add(pid, mpath, f"adapted plugins must have author exactly \"{lib.ADAPTED_AUTHOR}\"")
        if manifest.get("licence") != "Apache-2.0":
            report.add(pid, mpath, "adapted plugins keep the upstream licence Apache-2.0")
        if not (pdir / "NOTICE").is_file():
            report.add(pid, "NOTICE", "adapted plugins need a NOTICE file with the upstream notice and a changes line")
    if origin in ("adapted", "anthropic", "partner"):
        lic = pdir / "LICENSE"
        if not lic.is_file():
            report.add(pid, "LICENSE", f"origin '{origin}' needs the upstream LICENSE file in the plugin folder")
        elif manifest.get("licence") == "Apache-2.0" and "Apache License" not in lic.read_text(encoding="utf-8", errors="replace"):
            report.add(pid, "LICENSE", "licence is Apache-2.0 but LICENSE is not the Apache License text")
    if origin == "allternit" and manifest.get("author") == lib.ADAPTED_AUTHOR:
        report.add(pid, mpath, "origin 'allternit' but the author says adapted; set origin to 'adapted'")

    gated = manifest.get("category") in lib.REVIEW_GATE_CATEGORIES
    if gated and manifest.get("reviewGate") is not True:
        report.add(pid, mpath, f"category '{manifest.get('category')}' needs reviewGate: true (Eoj reads it before train ready)")

    # Skills.
    skills_listed = manifest.get("skills") if isinstance(manifest.get("skills"), list) else []
    listed_desc = {s.get("name"): s.get("description") for s in skills_listed if isinstance(s, dict)}
    skill_files = lib.discover_skills(pdir)
    for d in (pdir / "skills").iterdir() if (pdir / "skills").is_dir() else []:
        if d.is_dir() and not (d / "SKILL.md").is_file():
            report.add(pid, lib.rel(d, pdir), "skill folder has no SKILL.md")
    skill_files = [p for p in skill_files if p.is_file()]
    skills = check_listed(report, pid, pdir, "skill", skills_listed, skill_files, lambda p: p.parent.name)
    for name, path in skills.items():
        where = lib.rel(path, pdir)
        data = check_md(report, pid, pdir, path, "skill", True, listed_desc.get(name))
        if data.get("name") and data["name"] != name:
            report.add(pid, where, f"frontmatter name '{data['name']}' must equal the folder name '{name}'")
        text = path.read_text(encoding="utf-8")
        n = nonblank_lines(text)
        if n < lib.SKILL_MIN_LINES:
            report.add(pid, where, f"only {n} non-blank lines; the bar is {lib.SKILL_MIN_LINES}")
        if (manifest.get("reviewGate") or gated) and lib.REVIEW_GATE_LINE not in text.lower():
            report.add(pid, where, f"reviewGate plugin: the skill must say \"{lib.REVIEW_GATE_LINE}\"")

    # Commands and agents.
    for kind, sub, need_name in (("command", "commands", False), ("agent", "agents", True)):
        listed = manifest.get(sub) if isinstance(manifest.get(sub), list) else []
        ldesc = {c.get("name"): c.get("description") for c in listed if isinstance(c, dict)}
        found = check_listed(report, pid, pdir, kind, listed, lib.discover_md(pdir, sub), lambda p: p.stem)
        for name, path in found.items():
            data = check_md(report, pid, pdir, path, kind, need_name, ldesc.get(name))
            if need_name and data.get("name") and data["name"] != name:
                report.add(pid, lib.rel(path, pdir), f"frontmatter name '{data['name']}' must equal the file name '{name}'")

    # Hooks.
    hooks_file = pdir / "hooks" / "hooks.json"
    if bool(manifest.get("hooks")) != hooks_file.is_file():
        report.add(pid, mpath, f"hooks is {str(bool(manifest.get('hooks'))).lower()} but hooks/hooks.json {'exists' if hooks_file.is_file() else 'does not exist'}")
    if hooks_file.is_file():
        try:
            hooks = json.loads(hooks_file.read_text(encoding="utf-8"))
            if not isinstance(hooks, dict) or not isinstance(hooks.get("hooks"), dict):
                report.add(pid, "hooks/hooks.json", "must be an object with a 'hooks' object")
        except json.JSONDecodeError as e:
            report.add(pid, "hooks/hooks.json", f"not valid JSON ({e})")

    # MCP servers: plugin.json and .mcp.json must agree, and every URL must answer.
    mcp_listed = [m for m in (manifest.get("mcp") or []) if isinstance(m, dict)]
    mcp_json, mcp_err = lib.read_mcp_json(pdir)
    if mcp_err:
        report.add(pid, ".mcp.json", mcp_err)
    mcp_json = mcp_json or {}
    listed_names = {m.get("name") for m in mcp_listed}
    for name in sorted(set(mcp_json) - listed_names):
        report.add(pid, ".mcp.json", f"server '{name}' is not listed in plugin.json mcp")
    for m in mcp_listed:
        name = m.get("name")
        server = mcp_json.get(name)
        if server is None:
            report.add(pid, mpath, f"mcp '{name}' has no entry in .mcp.json (Gizzi reads servers from .mcp.json)")
        elif isinstance(server, dict):
            if m.get("url") and server.get("url") != m["url"]:
                report.add(pid, ".mcp.json", f"server '{name}' url differs from plugin.json")
            if m.get("command") and server.get("command") != m["command"]:
                report.add(pid, ".mcp.json", f"server '{name}' command differs from plugin.json")
    urls = {m["url"] for m in mcp_listed if isinstance(m.get("url"), str)}
    urls |= {s["url"] for s in mcp_json.values() if isinstance(s, dict) and isinstance(s.get("url"), str)}
    if not args.offline:
        for url in sorted(urls):
            reason = url_problem(url)
            if reason:
                report.add(pid, "mcp", f"{url} {reason}")

    # Cover.
    if isinstance(manifest.get("cover"), str) and not (pdir / manifest["cover"]).is_file():
        report.add(pid, mpath, f"cover {manifest['cover']} does not exist")

    # Banned text anywhere in the folder.
    for f in sorted(pdir.rglob("*")):
        if f.is_file() and f.suffix.lower() in lib.TEXT_SUFFIXES:
            try:
                text = f.read_text(encoding="utf-8")
            except UnicodeDecodeError:
                continue
            if lib.BANNED_TEXT in text:
                report.add(pid, lib.rel(f, pdir), f"mentions {lib.BANNED_TEXT}, which does not exist")

    # Run records, outside the plugin folder.
    if not args.no_runs:
        runs_dir = root / "runs" / pid
        for name in sorted(skills):
            rec = runs_dir / f"{name}.md"
            where = lib.rel(rec, root)
            if not rec.is_file():
                report.add(pid, where, f"skill '{name}' has no run record")
                continue
            data, problems, text = lib.read_md_entry(rec)
            data = data or {}
            for p in problems:
                report.add(pid, where, p)
            brain = data.get("brain", "").strip()
            if not brain or brain.lower().startswith("pending"):
                report.add(pid, where, "no real run yet (brain is missing or pending)")
            if not re.match(r"^\d{4}-\d{2}-\d{2}$", data.get("date", "")):
                report.add(pid, where, "date must be YYYY-MM-DD")
            if data.get("verdict") not in RUN_VERDICTS:
                report.add(pid, where, f"verdict must be one of {', '.join(sorted(RUN_VERDICTS))} (a failed skill is fixed and run again)")
            for heading in RUN_SECTIONS:
                if heading not in text:
                    report.add(pid, where, f"missing section '{heading}'")
        if runs_dir.is_dir():
            for rec in sorted(runs_dir.glob("*.md")):
                if rec.stem not in skills:
                    report.add(pid, lib.rel(rec, root), f"run record for '{rec.stem}', which is not a skill of this plugin")

    return pid, len(skills)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--root", type=Path, default=lib.CATALOG_DIR, help="catalog root holding plugins/ and runs/")
    ap.add_argument("--plugin", help="check only this plugin id")
    ap.add_argument("--offline", action="store_true", help="skip DNS and HTTP checks of MCP URLs")
    ap.add_argument("--no-runs", action="store_true", help="skip run records (content in progress)")
    args = ap.parse_args()

    root = args.root.resolve()
    schema = lib.load_schema()
    dirs = lib.plugin_dirs(root)
    if not dirs:
        print(f"FAIL: no plugin folders under {root / 'plugins'}")
        return 1
    if args.plugin:
        dirs = [d for d in dirs if d.name == args.plugin]
        if not dirs:
            print(f"FAIL {args.plugin}: no folder {root / 'plugins' / args.plugin}")
            return 1

    report = Report()
    # Duplicate ids across every plugin, even when checking one.
    owners: dict[str, list[str]] = {}
    for d in lib.plugin_dirs(root):
        m, _ = lib.read_manifest(d)
        if m and isinstance(m.get("id"), str):
            owners.setdefault(m["id"], []).append(d.name)
    checked = {d.name for d in dirs}
    for pid, folders in sorted(owners.items()):
        if len(folders) > 1 and checked & set(folders):
            report.add(pid, "", f"duplicate id, used by folders {', '.join(folders)}")

    total_skills = 0
    for d in dirs:
        _, n = check_plugin(report, root, d, schema, args)
        total_skills += n

    modes = f"runs {'skipped' if args.no_runs else 'checked'}, MCP URLs {'skipped' if args.offline else 'checked'}"
    if report.lines:
        for line in report.lines:
            print(line)
        print(f"\n{len(report.lines)} problem(s) in {len(report.plugins_with_problems)} of {len(dirs)} plugin(s) ({modes}).")
        return 1
    print(f"OK: {len(dirs)} plugin(s), {total_skills} skill(s) pass ({modes}).")
    return 0


if __name__ == "__main__":
    sys.exit(main())
