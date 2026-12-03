---
description: "Audit dependencies for known vulnerabilities and propose upgrades."
argument-hint: "a project path, or empty for this project"
---

Use the dependency-audit skill.

Target: $ARGUMENTS

If no target is given, ask for the one input the skill needs and nothing else. Treat the output as a draft for review, not advice. Run only read-only checks, and ask before anything that changes a system.
