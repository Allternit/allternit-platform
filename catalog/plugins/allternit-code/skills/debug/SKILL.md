---
name: debug
description: "Find the cause of a bug, failing test, crash or unexpected behaviour by working from evidence, then fix it with a test that reproduces it. Use when someone reports an error, a stack trace, a flaky test, wrong output, or says something that used to work no longer does."
version: 0.1.0
---

# Debug

Find the actual cause, prove it, and fix that cause. A change that makes the
symptom disappear without explaining it is not a fix.

## Inputs

- The symptom: error text, stack trace, wrong output, failing test name.
- What was expected, and what happens instead.
- When it started, what changed since, and how often it happens.
- Environment: version, OS, config, data involved.

If you cannot tell what "wrong" means, ask for the expected behaviour first.
If the problem only happens sometimes, ask for the last known good state and
how often it fails.

## Steps

1. **Reproduce.** Run the failing case yourself and get the same error. Cut
   it down to the smallest input and the fewest steps that still fail. If you
   cannot reproduce it, say so and collect more evidence (logs, versions,
   exact inputs) instead of guessing.
2. **Read the evidence.** Read the full error and the first frame in your own
   code. Read the log lines before the failure, not only the last one.
3. **Write down hypotheses.** List two or three possible causes. For each,
   name one observation that would rule it out.
4. **Narrow it down.** Test the cheapest check first. Useful moves:
   - print or log the value at the point where it first looks wrong;
   - bisect the history (`git bisect`) or the input to find the first bad point;
   - compare a working case with a failing case and list every difference;
   - remove half the code or data path and see which half still fails.
   Change one thing at a time and record each result.
5. **Confirm the cause.** You are done searching only when you can explain
   why the failure happens and predict what a change will do to it.
6. **Write a failing test** that reproduces the bug through the public
   interface, then fix the cause, and watch the test pass.
7. **Look sideways.** Search for the same pattern elsewhere in the code and
   fix siblings in the same change.
8. **Run the wider tests** that touch the area, and remove any debug output.

## Reference

`references/playbook.md` has a hypothesis log template, how to bisect with
`git bisect`, and how to read stack traces in Python, JavaScript, Go, Rust,
Java and Swift.

## Rules

- Do not change code at random to see what happens.
- Do not add a retry, a sleep, a null check or a catch-all that hides the
  failure unless you can show that is the cause.
- Do not blame the framework, the compiler or the network before you have
  ruled out your own code.
- Flaky means a cause you have not found yet: shared state, time, ordering,
  randomness or an unawaited task. Find it.
- Do not run destructive git commands (`reset --hard`, `clean`, forced
  checkout) or push anything unless the user says so. Bisect on a clean tree.
- Do not delete or skip a failing test to get green.

## Output shape

```
## Cause
<one paragraph: what is wrong and why it produces the symptom>

## Evidence
<how you reproduced it, what you observed, what you ruled out>

## Fix
<what changed and why it addresses the cause>

## Test
<the test added and what it asserts>

## Related
<similar code checked or changed, anything still open>
```

## Check before sending

- The reproduction fails before the fix and passes after, and you ran both.
- The explanation covers every symptom reported, not only the first.
- You say plainly what you could not verify.

## Reference

- `references/example.md`: a session log with a hypothesis list, in the fictional repo northwind-orders (TypeScript and Python). Match its shape, not its content.
