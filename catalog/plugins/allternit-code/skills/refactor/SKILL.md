---
name: refactor
description: "Restructure existing code to make it simpler to read and change without changing what it does, in small steps that keep the tests green. Use when someone asks to clean up, simplify, split, rename, extract, deduplicate or modernise code."
version: 0.1.0
---

# Refactor

Change the structure of code and keep its behaviour exactly the same. If
behaviour changes, it is no longer a refactor and must be called out.

## Inputs

- The code to change, and the reason: hard to read, duplicated, too large,
  hard to test, blocking a feature.
- Optional: the limits (public API must stay, no new dependencies, files
  that must not be touched).

If there is no reason given, ask for one. A refactor with no goal has no
stopping point.

## Steps

1. **Set a safety net.** Run the existing tests first and note the result. If
   the code is not covered, write tests that pin its current behaviour,
   including the odd cases, before you touch it. Test through the public
   interface so the tests survive the refactor.
2. **Name the target.** Write one sentence: "After this, X is easier because Y."
   Stop when you reach it.
3. **Plan small steps.** Each step changes one thing and leaves the tests
   passing: rename, extract a function, move a function, inline a variable,
   replace a conditional with a lookup, remove dead code.
4. **Do one step, run the tests, repeat.** If a test fails, undo the last step
   by editing it back rather than patching forward.
5. **Keep commits readable.** Separate pure moves and renames from edits, so a
   reviewer can see that a move changed nothing.
6. **Check callers.** Before changing a signature, search every caller and
   update them in the same change.
7. **Finish by re-reading** the result as a reviewer: is it clearer, and is
   the diff smaller than the reason demands?

## Good targets

- A function that does several jobs: split by job, name each by what it returns.
- Copied blocks: extract only after the third copy, or when the copies must
  change together.
- Deep nesting: use early returns and guard clauses.
- Flags passed through many layers: replace with a value or a small object.
- Names that mislead: rename to what the thing is now.
- Dead code, unused parameters, commented-out code: delete it. Version
  control keeps the history.

## Keeping behaviour the same

- Tests first. If the code has no tests, write characterization tests that
  record what it does today (including odd outputs), run them green, and only
  then change structure. Do not "fix" a pinned oddity inside the refactor;
  note it as a follow-up.
- One kind of change per step, and one commit per step when the user wants
  commits. Make moves and renames separate from edits.
- No restyles beyond the ask: no reformatting untouched lines, no import
  reordering, no naming sweeps outside the stated scope.
- Run the tests after every step. If one fails, undo that step by hand-editing
  it back. Do not use `git reset --hard`, `git checkout -- <file>` or
  `git clean` unless the user tells you to.
- Commit only when the user asks. Never push, merge or rewrite history.

## Rules

- Do not mix a feature or a bug fix into a refactor. Note the bug and fix it
  separately, or call it out as its own commit.
- Do not change public behaviour, error messages, ordering of output or
  performance characteristics without saying so.
- Do not introduce an abstraction for one use. Three similar lines are
  cheaper than a wrong abstraction.
- Do not rewrite what you can restructure. Prefer many small safe steps.
- Do not touch files outside the stated scope.

## Output shape

```
## Goal
<one sentence>

## Changes
<ordered list of the steps taken, one line each>

## Behaviour
<unchanged, with the tests that show it; or each deliberate difference>

## Follow-ups
<bugs or problems noticed and not fixed, with where>
```

## Check before sending

- The same tests pass before and after, and you ran them.
- Every caller of a changed signature is updated.
- The diff contains only what the goal needs.

## Reference

- `references/example.md`: a refactor plan, in the fictional repo northwind-orders (TypeScript and Python). Match its shape, not its content.
