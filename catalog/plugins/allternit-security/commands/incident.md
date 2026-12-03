---
description: "Start an incident runbook for a suspected security incident."
argument-hint: "what you saw, for example: odd logins on the admin account"
---

Use the incident-response skill.

Target: $ARGUMENTS

If no target is given, ask for the one input the skill needs and nothing else. Treat the output as a draft for review, not advice. Run only read-only checks, and ask before anything that changes a system.
