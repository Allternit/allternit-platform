"""Shared helpers for check_catalog.py and build_catalog.py.

Python 3 standard library only. Both scripts import this file from their own
folder, so run them as `python3 catalog/scripts/<script>.py`.
"""

from __future__ import annotations

import json
import os
import re
from pathlib import Path

SCRIPTS_DIR = Path(__file__).resolve().parent
CATALOG_DIR = SCRIPTS_DIR.parent
SCHEMA_PATH = CATALOG_DIR / "schema.json"

MANIFEST_REL = Path(".claude-plugin") / "plugin.json"
# The catalog folder is a Gizzi directory marketplace: this file sits at
# <catalog root>/.claude-plugin/marketplace.json and Gizzi resolves each
# plugin's "./plugins/<id>" source against the catalog root.
MARKETPLACE_REL = Path(".claude-plugin") / "marketplace.json"
MARKETPLACE_NAME = "allternit"
MARKETPLACE_OWNER = {"name": "Allternit"}
MARKETPLACE_DESCRIPTION = "Plugins Allternit ships in the Catalog."
# Fields of the first contract (#3545 before the amendment). Gizzi's manifest
# schema reads these keys with other shapes, so a plugin that has them fails to load.
OLD_SHAPE_KEYS = ("skills", "commands", "agents", "hooks", "mcp", "mcpServers")
ADAPTED_AUTHOR = "Allternit, adapted from Anthropic (Apache-2.0)"
REVIEW_GATE_CATEGORIES = {"legal", "finance", "hr", "security"}
REVIEW_GATE_LINE = "draft for review, not advice"
SKILL_MIN_LINES = 40
BANNED_TEXT = "plugins.anthropic.com"
TEXT_SUFFIXES = {".md", ".json", ".txt", ".yaml", ".yml", ".toml", ".sh", ".py", ".js", ".ts", ""}


# ---------------------------------------------------------------- frontmatter

_YAML_SPECIAL_START = tuple("[]{}&*!|>%@`'\"")


def parse_frontmatter(text: str) -> tuple[dict[str, str] | None, list[str], str]:
    """Parse the simple YAML frontmatter used by SKILL.md, commands and agents.

    Returns (data, problems, body). data is None when there is no frontmatter.
    Supports `key: value`, quoted values and `>` / `|` block scalars. Nested
    keys under an empty value are kept as raw text. Problems lists values that
    a real YAML parser (Gizzi's) would read differently or reject.
    """
    lines = text.splitlines()
    if not lines or lines[0].strip() != "---":
        return None, [], text
    try:
        end = next(i for i in range(1, len(lines)) if lines[i].strip() == "---")
    except StopIteration:
        return None, ["frontmatter has no closing ---"], text
    data: dict[str, str] = {}
    problems: list[str] = []
    i = 1
    while i < end:
        line = lines[i]
        if not line.strip() or line.lstrip().startswith("#"):
            i += 1
            continue
        if line[0] in " \t":
            i += 1  # nested value of the previous key
            continue
        m = re.match(r"^([A-Za-z0-9_-]+):(.*)$", line)
        if not m:
            problems.append(f"frontmatter line {i + 1} is not 'key: value': {line.strip()}")
            i += 1
            continue
        key, raw = m.group(1), m.group(2).strip()
        if raw in (">", "|", ">-", "|-", ">+", "|+"):
            block: list[str] = []
            i += 1
            while i < end and (not lines[i].strip() or lines[i][0] in " \t"):
                block.append(lines[i].strip())
                i += 1
            joiner = " " if raw.startswith(">") else "\n"
            data[key] = joiner.join(b for b in block if b).strip()
            continue
        if raw[:1] in ("'", '"'):
            q = raw[0]
            if len(raw) < 2 or not raw.endswith(q):
                problems.append(f"frontmatter '{key}' has an unclosed quote")
                data[key] = raw.strip(q)
            else:
                data[key] = raw[1:-1].replace("\\\"", '"') if q == '"' else raw[1:-1].replace("''", "'")
        else:
            if raw.startswith(_YAML_SPECIAL_START) and raw not in ("[]", "{}"):
                if not (raw.startswith("[") and raw.endswith("]")):
                    problems.append(f"frontmatter '{key}' starts with '{raw[0]}': wrap the value in double quotes")
            if ": " in raw:
                problems.append(f"frontmatter '{key}' contains ': ' unquoted (YAML reads it as a map): wrap the value in double quotes")
            if " #" in raw:
                problems.append(f"frontmatter '{key}' contains ' #' unquoted (YAML drops the rest as a comment): wrap the value in double quotes")
            data[key] = raw
        i += 1
    body = "\n".join(lines[end + 1:])
    return data, problems, body


# ---------------------------------------------------------------- schema

def load_schema() -> dict:
    return json.loads(SCHEMA_PATH.read_text(encoding="utf-8"))


_TYPES = {
    "string": lambda v: isinstance(v, str),
    "boolean": lambda v: isinstance(v, bool),
    "integer": lambda v: isinstance(v, int) and not isinstance(v, bool),
    "number": lambda v: isinstance(v, (int, float)) and not isinstance(v, bool),
    "object": lambda v: isinstance(v, dict),
    "array": lambda v: isinstance(v, list),
    "null": lambda v: v is None,
}


def validate(value, schema: dict, root: dict, where: str = "") -> list[str]:
    """Validate value against the subset of JSON Schema that schema.json uses.

    Keywords: $ref (#/$defs/..), type, required, properties,
    additionalProperties (bool), enum, const, pattern, minLength, items,
    minItems, anyOf.
    """
    loc = where or "(top)"
    if "$ref" in schema:
        ref = schema["$ref"]
        if not ref.startswith("#/$defs/"):
            return [f"{loc}: schema uses an unsupported $ref {ref}"]
        return validate(value, root["$defs"][ref[len("#/$defs/"):]], root, where)
    out: list[str] = []
    if "anyOf" in schema:
        branches = [validate(value, s, root, where) for s in schema["anyOf"]]
        if all(branches):
            out.append(f"{loc}: matches none of the allowed shapes ({'; '.join(b[0] for b in branches)})")
        return out
    t = schema.get("type")
    if t is not None:
        types = t if isinstance(t, list) else [t]
        if not any(_TYPES[x](value) for x in types):
            return [f"{loc}: must be {' or '.join(types)}, got {type(value).__name__}"]
    if "const" in schema and value != schema["const"]:
        out.append(f"{loc}: must be {json.dumps(schema['const'])}")
    if "enum" in schema and value not in schema["enum"]:
        out.append(f"{loc}: {json.dumps(value)} is not one of {', '.join(map(str, schema['enum']))}")
    if isinstance(value, str):
        if "minLength" in schema and len(value.strip()) < schema["minLength"]:
            out.append(f"{loc}: must not be empty" if schema["minLength"] == 1 else f"{loc}: shorter than {schema['minLength']} characters")
        if "pattern" in schema and not re.search(schema["pattern"], value):
            out.append(f"{loc}: {json.dumps(value)} does not match {schema['pattern']}")
    if isinstance(value, dict):
        for key in schema.get("required", []):
            if key not in value:
                out.append(f"{loc}: missing required field '{key}'")
        props = schema.get("properties", {})
        for key, sub in value.items():
            child = f"{where}.{key}" if where else key
            if key in props:
                out.extend(validate(sub, props[key], root, child))
            elif schema.get("additionalProperties") is False:
                out.append(f"{loc}: unknown field '{key}'")
    if isinstance(value, list):
        if "minItems" in schema and len(value) < schema["minItems"]:
            out.append(f"{loc}: needs at least {schema['minItems']} item(s)")
        if "items" in schema:
            for n, item in enumerate(value):
                out.extend(validate(item, schema["items"], root, f"{where}[{n}]"))
    return out


# ---------------------------------------------------------------- plugin walk

def plugin_dirs(root: Path) -> list[Path]:
    base = root / "plugins"
    if not base.is_dir():
        return []
    return sorted(p for p in base.iterdir() if p.is_dir() and not p.name.startswith("."))


def read_manifest(plugin_dir: Path) -> tuple[dict | None, str | None]:
    path = plugin_dir / MANIFEST_REL
    if not path.is_file():
        return None, f"{MANIFEST_REL}: missing (Gizzi reads the manifest only from this path)"
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except json.JSONDecodeError as e:
        return None, f"{MANIFEST_REL}: not valid JSON ({e})"
    if not isinstance(data, dict):
        return None, f"{MANIFEST_REL}: must be a JSON object"
    return data, None


def read_md_entry(path: Path) -> tuple[dict[str, str] | None, list[str], str]:
    text = path.read_text(encoding="utf-8")
    data, problems, body = parse_frontmatter(text)
    return data, problems, text


def discover_skills(plugin_dir: Path) -> list[Path]:
    d = plugin_dir / "skills"
    if not d.is_dir():
        return []
    return sorted(p / "SKILL.md" for p in d.iterdir() if p.is_dir())


def discover_md(plugin_dir: Path, sub: str) -> list[Path]:
    d = plugin_dir / sub
    if not d.is_dir():
        return []
    return sorted(p for p in d.iterdir() if p.is_file() and p.suffix == ".md")


def read_mcp_json(plugin_dir: Path) -> tuple[dict | None, str | None]:
    path = plugin_dir / ".mcp.json"
    if not path.is_file():
        return None, None
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except json.JSONDecodeError as e:
        return None, f".mcp.json: not valid JSON ({e})"
    if isinstance(data, dict) and isinstance(data.get("mcpServers"), dict):
        data = data["mcpServers"]
    if not isinstance(data, dict):
        return None, ".mcp.json: must be an object of server name -> server"
    return data, None


def author_name(manifest: dict) -> str | None:
    a = manifest.get("author")
    return a.get("name") if isinstance(a, dict) else None


def gizzi_manifest_problems(manifest: dict) -> list[str]:
    """Problems Gizzi's PluginManifestSchema (cmd/gizzi-code/src/shared/utils/plugins/schemas.ts)
    would raise. Gizzi refuses to load a plugin whose plugin.json fails it.

    Gizzi drops unknown top-level keys, so only the keys it knows are checked.
    """
    out: list[str] = []
    name = manifest.get("name")
    if not isinstance(name, str) or not name:
        out.append("Gizzi: name must be a non-empty string")
    elif " " in name:
        out.append("Gizzi: name cannot contain spaces")
    for key in ("version", "description", "repository", "license"):
        if key in manifest and not isinstance(manifest[key], str):
            out.append(f"Gizzi: {key} must be a string")
    if "author" in manifest:
        a = manifest["author"]
        if not isinstance(a, dict) or not isinstance(a.get("name"), str) or not a["name"]:
            out.append('Gizzi: author must be an object with a name, e.g. {"name": "Allternit"}')
        else:
            for k in ("email", "url"):
                if k in a and not isinstance(a[k], str):
                    out.append(f"Gizzi: author.{k} must be a string")
    if "homepage" in manifest and not (isinstance(manifest["homepage"], str) and re.match(r"^https?://\S+$", manifest["homepage"])):
        out.append("Gizzi: homepage must be a URL")
    if "keywords" in manifest and not (isinstance(manifest["keywords"], list) and all(isinstance(k, str) for k in manifest["keywords"])):
        out.append("Gizzi: keywords must be a list of strings")
    for key in OLD_SHAPE_KEYS:
        if key in manifest:
            out.append(f"'{key}' is the old contract shape and Gizzi reads it differently: remove it (Gizzi finds skills/, commands/, agents/, hooks/hooks.json and .mcp.json in the folder)")
    return out


def mcp_entries(plugin_dir: Path) -> list[dict]:
    """catalog.json's mcp list, read from .mcp.json (the file Gizzi loads)."""
    servers, _ = read_mcp_json(plugin_dir)
    out = []
    for name, server in sorted((servers or {}).items()):
        if not isinstance(server, dict):
            continue
        item: dict = {"name": name}
        if isinstance(server.get("url"), str):
            item["url"] = server["url"]
        elif isinstance(server.get("command"), str):
            item["command"] = server["command"]
            if isinstance(server.get("args"), list):
                item["args"] = [str(a) for a in server["args"]]
        out.append(item)
    return out


def build_marketplace(entries: list[dict]) -> dict:
    """catalog/.claude-plugin/marketplace.json: the catalog as a Gizzi directory marketplace."""
    return {
        "name": MARKETPLACE_NAME,
        "owner": MARKETPLACE_OWNER,
        "metadata": {"description": MARKETPLACE_DESCRIPTION},
        "plugins": [
            {
                "name": e["id"],
                "source": f"./{e['path']}",
                "description": e["description"],
                "version": e["version"],
                "category": e["category"],
            }
            for e in sorted(entries, key=lambda e: str(e.get("id")))
        ],
    }


def rel(path: Path, base: Path) -> str:
    return os.path.relpath(path, base).replace(os.sep, "/")


def build_entry(plugin_dir: Path, manifest: dict) -> dict:
    """The catalog.json entry for one plugin. Descriptions come from frontmatter."""

    def md_list(paths: list[Path], name_from_file: bool) -> list[dict]:
        items = []
        for p in paths:
            fm, _, _ = read_md_entry(p)
            fm = fm or {}
            name = p.stem if name_from_file else fm.get("name", p.parent.name)
            items.append({"name": name, "description": fm.get("description", ""), "path": rel(p, plugin_dir)})
        return sorted(items, key=lambda x: x["name"])

    skills = md_list(discover_skills(plugin_dir), name_from_file=False)
    commands = md_list(discover_md(plugin_dir, "commands"), name_from_file=True)
    agents = md_list(discover_md(plugin_dir, "agents"), name_from_file=True)
    entry = {
        "id": manifest.get("id"),
        "name": manifest.get("name"),
        "displayName": manifest.get("displayName"),
        "description": manifest.get("description"),
        "version": manifest.get("version"),
        "author": author_name(manifest),
        "licence": manifest.get("licence"),
        "origin": manifest.get("origin"),
        "defaultOn": manifest.get("defaultOn"),
        "category": manifest.get("category"),
        "reviewGate": manifest.get("reviewGate"),
        "path": f"plugins/{plugin_dir.name}",
    }
    if manifest.get("cover"):
        entry["cover"] = manifest["cover"]
    if manifest.get("homepage"):
        entry["homepage"] = manifest["homepage"]
    entry.update({
        "skills": skills,
        "commands": commands,
        "agents": agents,
        "hooks": (plugin_dir / "hooks" / "hooks.json").is_file(),
        "mcp": mcp_entries(plugin_dir),
        "counts": {"skills": len(skills), "commands": len(commands), "agents": len(agents)},
    })
    return entry
