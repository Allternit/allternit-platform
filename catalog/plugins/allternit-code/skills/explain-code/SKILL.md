---
name: explain-code
description: "Explain what a piece of code, a file, a function or a whole repository does, at the depth the reader needs, with a map of how the parts connect. Use when someone asks how code works, what it does, where something happens, or wants to understand an unfamiliar codebase."
version: 0.1.0
---

# Explain code

Give the reader a correct mental model of the code, at their level, in the
order they need it. Correct comes first: every claim comes from code you read.

## Inputs

- The code: a snippet, file, function, module or repository.
- Who is asking: a new teammate, a reviewer, a non-programmer, someone who
  knows the language but not this codebase.
- The question behind it: "how does login work?", "why is this slow?", "where
  do I add a field?"

If the reader and the question are not clear, ask one short question. If you
cannot ask, assume a developer new to this codebase and say so.

## Steps

1. **Find the entry points.** For a repository: the README, the manifest
   (package.json, Cargo.toml, pyproject), the main file, the routes or
   commands. For a function: its callers and its tests.
2. **Trace one real path** from input to output. Follow a single request,
   command or event through the code, naming each file and function it
   passes. This path is the spine of the explanation.
3. **Say what each part is for**, in one line, in terms of the job it does and
   not the syntax it uses.
4. **Note what is surprising:** hidden side effects, global state, magic
   values, ordering requirements, code that looks wrong but is deliberate,
   and anything the comments contradict.
5. **Confirm what you can.** Run the code or its tests if that is cheap. Mark
   anything you inferred but did not verify.
6. **Fit the depth to the reader.** Start with the one-paragraph overview.
   Add detail layer by layer, and stop where the question is answered.

## Rules

- Quote file paths and function names exactly, so the reader can open them.
- Explain what the code does, then why, when the reason is knowable from the
  history, comments or tests. If the reason is a guess, say it is a guess.
- Do not read the code aloud line by line. Group lines by purpose.
- Do not explain basics the reader already knows, or define terms they did
  not ask about. Define a project-specific term once.
- Do not invent behaviour for code you did not open. Say "not checked".
- Do not suggest changes unless asked. Mention a real bug you saw in a
  separate line at the end.
- A diagram helps for flows with more than three steps. Keep it to the real
  components.

## Output shape

```
## In one paragraph
<what this code is for and how it works, at the top level>

## How it flows
1. <step> (<file>: <function>)
2. <step> (<file>: <function>)

## The parts
- <file or module>: <the job it does>

## Worth knowing
- <surprise, constraint or gotcha>

## Not checked
- <what you inferred or did not open>
```

## Check before sending

- Every function and path you named exists.
- The flow matches what the code does, not what its names suggest.
- The answer reaches the reader's actual question.

## Reference

- `references/example.md`: an explanation of a checkout flow, in the fictional repo northwind-orders (TypeScript and Python). Match its shape, not its content.
