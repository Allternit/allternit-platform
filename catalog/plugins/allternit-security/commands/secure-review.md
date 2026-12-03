---
description: "Security review of a repo, folder, PR, or diff."
argument-hint: "a repo path, branch, PR number, or empty for the current diff"
---

Use the secure-code-review skill.

Target: $ARGUMENTS

If no target is given, ask for the one input the skill needs and nothing else. Treat the output as a draft for review, not advice. Run only read-only checks, and ask before anything that changes a system.
