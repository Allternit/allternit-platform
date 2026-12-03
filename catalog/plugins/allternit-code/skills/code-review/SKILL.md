---
name: code-review
description: "Review a diff, pull request, branch or set of files for correctness bugs, risky changes and missing tests, and report findings ranked by severity. Use when someone asks for a code review, a second look at a change, or whether a PR is safe to merge."
version: 0.1.0
---

# Code review

Find the problems in a change that would hurt a user or the next developer,
and say them clearly enough to act on. A review is not a style critique and
not a rewrite.

## Inputs

- The change: a diff, PR link or number, branch name, or list of files.
- Optional: the intent (ticket, PR description), the language and framework,
  team conventions, and how deep to go.

If you only have a file and no diff, say so, and review the file as it is.
If the intent is not stated, infer it from the change and state your
assumption in one line so the author can correct it.

## Steps

1. Read the whole diff before commenting. Note which files changed, which
   behaviour changed, and which tests changed with them.
2. Work out the intent. A change is correct only against what it is meant to do.
3. Walk the changed code path with real inputs: the normal case, an empty
   input, a missing value, the largest input, a repeated call, a failure
   halfway through. Run the code or the tests if you can.
4. Check each category below. Spend time where the risk is.
5. Rank what you found, drop anything you cannot defend, and write it up.

## What to check

- **Correctness:** wrong condition, off-by-one, inverted check, wrong variable,
  unhandled null or empty case, wrong type or unit, stale value after an update.
- **Failure handling:** swallowed errors, missing cleanup, partial writes,
  retries that repeat side effects, timeouts, resources not closed.
- **Concurrency and state:** shared mutable state, race between check and use,
  ordering assumptions, cache that outlives the data.
- **Security:** untrusted input reaching a query, shell, path or template;
  missing authorisation on a new route; secrets in code or logs.
- **Data and compatibility:** schema or API changes that break existing
  callers, data or clients; migrations that are not reversible.
- **Performance:** a query or call inside a loop, unbounded growth, work done
  on every request that could be done once.
- **Tests:** does a test fail without this change? Does it assert what the
  user gets? Are the new branches covered?
- **Maintainability:** only what will cause a real problem, such as a
  misleading name, duplicated logic that will drift, or a hidden side effect.

## Severity scale

- **Blocking:** wrong result, data loss, security hole, crash, broken
  contract. The change should not merge until it is fixed or answered.
- **Should fix:** a real weakness that will cost time or cause a bug later,
  but the change works today. Fix now or file a follow-up.
- **Nit:** small and optional (a name, a comment). Say "nit" and keep it
  short; never block on one.

Use these three words in the report. Put the findings under "Must fix" as
blocking, "Should fix", and a short "Nit" list.

## Deep security passes

This skill gives a security check at review depth only. For a full security
pass (threat model, auth flows, injection review), use the Security plugin's
`secure-code-review` skill if it is installed. This is a pointer, not a
dependency: the review still works without it.

## Rules

- Every finding names the file and line, says what is wrong, shows the input
  or sequence that triggers it, and suggests a fix.
- Do not report a guess as a bug. If you are not sure, label it a question.
- Do not comment on formatting a linter handles, or on taste.
- Do not praise filler. One line on what is done well is enough.
- Do not approve, merge, push or comment on the PR host unless the user asks. The decision belongs to the human reviewers.
- Stay inside the diff unless the change breaks code outside it.

## Output shape

```
## Summary
<2-3 sentences: what the change does, and your overall read>

## Must fix
1. <file:line> <problem>. Trigger: <input or sequence>. Fix: <suggestion>.

## Should fix
- <file:line> <problem and suggestion>

## Nit
- <file:line> <small point>

## Questions
- <file:line> <what you could not determine>

## Tests
<what is covered, what is missing>
```

Leave out an empty section. If you found nothing, say what you checked.

## Check before sending

- Each "must fix" is reproducible from what you wrote.
- Nothing in the list is a preference dressed up as a defect.
- You named what you did not review (files too large, generated code).

## Reference

- `references/example.md`: a review of a small change, with file:line findings, in the fictional repo northwind-orders (TypeScript and Python). Match its shape, not its content.
