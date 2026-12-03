---
name: write-tests
description: "Write tests that can fail, check what the user gets, and mock only the edges of the system. Use when someone asks for tests, wants coverage for a bug fix or new logic, or asks you to review or improve existing tests."
version: 0.1.0
---

# Write tests

A test earns its place by catching a bug. Write a test only when it can fail
for a reason that matters to a user.

## Inputs

- The code under test, and what it is supposed to do.
- For a bug fix: the steps or input that trigger the bug.
- The test framework and conventions already in the repository. Read an
  existing test file first and match it.

If the intended behaviour is unclear, ask. A test that records accidental
behaviour locks in a bug.

## When to write a test

- **Tricky logic:** branching, parsing, dates and time zones, money,
  permissions, state machines, anything with edge cases.
- **A bug fix:** write the test first, watch it fail for the right reason,
  then fix the code.
- **Skip it** for plain wiring, pass-through code, and layout or markup that
  has no logic. A test that cannot fail adds cost and no safety.

## Reference

`references/frameworks.md` shows how to find and run the existing test setup
for vitest, jest, pytest, go test, cargo test, XCTest and JUnit, and how to
match the project's style. Never add a new framework or runner without asking.

## Steps

1. List the behaviours as plain sentences: "rejects an expired token",
   "keeps the last row when two share a timestamp".
2. For each, choose the cases: a normal one, each boundary (empty, one, many,
   largest, just past the limit), each error path, and the case that
   motivated the work.
3. Name each test after the behaviour, so a failure reads as a sentence.
4. Arrange, act, assert, with one behaviour per test. Keep setup short and
   visible inside the test.
5. Assert **what the user gets**: the returned value, the response body and
   status, the visible text, the stored row, the file written. Do not assert
   how many times an internal function was called.
6. **Mock only the edges:** model and vendor APIs, payments, the clock, the
   network, randomness. Use the real store, the real route and the real
   modules. For a database, use a real one (a container or a temporary file).
7. Call the public interface. Do not import private helpers.
8. **Make it fail once.** Break the code on purpose, or revert the fix, and
   confirm the test goes red with a clear message. Then restore it.
9. Run the test several times, and in a different order, to catch flakiness.

## Rules

- No test without an assertion. No skipped or commented-out tests left behind.
- No snapshot tests of markup or large objects that nobody will read.
- Do not add a test framework, runner or plugin the repo does not already use.
- No sleeps. Wait on a condition or control the clock.
- No shared state between tests. Each one sets up and cleans up after itself.
- No tests that read the source file to look for strings, unless the test
  guards a named regression and says which.
- Do not copy the implementation into the test to compute the expected
  value. Write the expected value by hand.
- Throwaway scripts used to explore are not tests. Keep them out of the tree.

## Output shape

Return the test file(s) and a short note:

```
## Covers
<behaviours, one per line>

## Not covered
<what is left out and why>

## Proof
<how you saw each test fail, and the final run result>
```

## Check before sending

- Each test fails when the behaviour it names is broken.
- Each assertion is about output the user or caller sees.
- Mocks exist only at the system's edges.

## Reference

- `references/example.md`: a test file written to match the repo, in the fictional repo northwind-orders (TypeScript and Python). Match its shape, not its content.
