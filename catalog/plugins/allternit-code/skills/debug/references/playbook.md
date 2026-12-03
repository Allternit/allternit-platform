# Debug playbook

## Hypothesis log template
```
Symptom:     <exact error or wrong output>
Expected:    <what should happen>
Repro:       <smallest command or input that fails>

H1  <possible cause>
    Rule out by: <one observation>
    Result:      <what you saw>      Status: open | ruled out | confirmed
H2  ...
```
Keep it in the reply or a scratch note, not in the repository. Change one
thing at a time and record each result.

## Bisecting with git
Use it when something worked before and you have a known good commit.
1. `git bisect start`
2. `git bisect bad` (current commit), `git bisect good <known-good-sha>`
3. Run the repro at each commit git checks out, and answer `good` or `bad`.
   With a script that exits 0 for good and non-zero for bad:
   `git bisect run <your-repro-command>`
4. Git prints the first bad commit. Read that commit and confirm the cause.
5. `git bisect reset` returns you to your branch.

Bisect checks out old commits, so start with a clean working tree. Ask the
user before stashing or discarding their changes. Bisect the input or the
config the same way when history is not the problem: halve it, test, repeat.

## Reading stack traces
Start with the error message, then find the first frame in your own code.
Frames from libraries show how you got there; yours show where to look.

- **Python:** the traceback reads oldest call first, so the error is at the
  bottom. Read the last line, then the nearest frame in your package. Chained
  errors ("During handling of...") show the original cause above the second one.
- **JavaScript / TypeScript:** the top line is the error, the first `at` line
  is the throw site. In a bundled app, use source maps. For promises, check
  for an unawaited call or a missing `.catch`.
- **Go:** a panic prints the goroutine stack with the panic site first. A
  returned error has no trace; look at where it was wrapped (`%w`) or logged.
- **Rust:** set `RUST_BACKTRACE=1`. Find the first frame in your crate.
  `unwrap()` on `None` or `Err` names the line but not the reason; log the value.
- **Java / Kotlin:** the first line is the exception, then frames. Read
  `Caused by:` at the bottom; that is the root cause.
- **Swift / iOS:** a crash log names the thread and the faulting frame;
  `EXC_BAD_ACCESS` points at memory, "Fatal error" shows the message and line.

If there is no trace, add a log at the boundary where the value first looks
wrong, not a catch-all around everything.
