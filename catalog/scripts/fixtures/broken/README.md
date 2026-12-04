# Broken fixture

A catalog root that must FAIL `check_catalog.py`. It shows what the check
catches. Do not fix it.

    python3 catalog/scripts/check_catalog.py --offline --no-runs --root catalog/scripts/fixtures/broken   # exit 1
    python3 catalog/scripts/check_catalog.py --offline --root catalog/scripts/fixtures/broken             # exit 1, plus run-record lines

What is wrong on purpose:
- broken-legal: adapted plugin with the wrong author, no LICENSE or NOTICE,
  no licence field, category legal without reviewGate, a short SKILL.md with
  no "draft for review, not advice" line, a skill with no frontmatter, an
  unquoted description with ": ", a listed skill that is not on disk, an MCP
  server only in .mcp.json, and a plugins.anthropic.com URL.
- broken-copy: reuses the id broken-legal (duplicate id, id != folder name).
- both: the first contract's plugin.json shape (author as a string; skills,
  commands, agents, hooks and mcp lists), which Gizzi refuses to load.
- the root has no .claude-plugin/marketplace.json.
