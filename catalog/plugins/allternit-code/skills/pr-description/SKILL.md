---
name: pr-description
description: "Write a pull request title and description from a diff or branch: what changed, why, how it was checked, and what could break. Use when someone is about to open a pull request, asks for a PR description or commit message, or wants a change summarised for reviewers."
version: 0.1.0
---

# PR description

Write the description a reviewer needs to review the change quickly and
safely, and that still makes sense in the history a year from now.

## Inputs

- The diff, the branch, or the commits.
- The reason: ticket, issue, bug report, or the person's own explanation.
- Optional: the repository's PR template, and how the change was tested.

Read the actual diff. Do not describe what the branch name or the commit
messages say it does. If the reason is not in the inputs, ask for it. If you
cannot, write what changed and mark the reason "not stated".

## Steps

1. Read the full diff and group the changes by purpose, not by file.
2. Find the one-sentence summary: what changes for the user or the system.
3. Find the why. A bug: what failed and for whom. A feature: what it lets a
   user do. A refactor: what it makes easier.
4. List the notable decisions: a trade-off, an approach you chose over
   another, a thing deliberately left out.
5. Record how it was checked: tests added or run, commands, the manual steps
   and what you saw. Include only checks that were actually run.
6. Name the risks: migrations, changed routes or contracts, auth, money,
   performance, behaviour users will notice, and the way to roll back.
7. Call out what the reviewer should look at first, and anything that is
   mechanical (moves, renames, generated files).
8. Write the title: imperative, under about 70 characters, naming the
   outcome ("Reject expired tokens on refresh"), not the files.

## Rules

- Do not claim a test passed unless it ran. Write "not run" when that is true.
- Do not list every file. The diff does that.
- Do not hide a breaking change or a migration in a bullet. Put it in the
  risk section, in plain words.
- Keep unrelated changes out, or name them and say why they are included.
- Link the issue or ticket if one exists. Do not invent one.
- No filler ("This PR aims to", "As discussed"). Say what changed.
- Add screenshots or output only when they exist, for UI or output changes.

## Output shape

```
<Title>

## What
<1-3 sentences: what changes for the user or system>

## Why
<the problem or the goal; link the issue>

## How
<the approach and the decisions worth knowing>

## Verify
<tests and manual checks, with results; or "not run">

## Risk
<what could break, migrations, rollback; or "low: <reason>">

## Review notes
<where to start, what is mechanical>
```

If the repository has its own template, fill that in and keep its headings.

## Check before sending

- The summary matches the diff, not the branch name.
- Every check listed was run.
- The risk section would let someone decide whether to merge on a Friday.

## Reference

- `references/example.md`: a filled-in PR description, in the fictional repo northwind-orders (TypeScript and Python). Match its shape, not its content.
