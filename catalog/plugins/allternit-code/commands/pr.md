---
description: "Write a pull request description from the current branch or a given change."
argument-hint: "a branch, PR number, or notes about the change; empty for the current branch"
---

Use the pr-description skill.

Write the PR description for: $ARGUMENTS

If nothing is given, use the diff between this branch and its base. Do not open or edit the PR; give the text to review.
