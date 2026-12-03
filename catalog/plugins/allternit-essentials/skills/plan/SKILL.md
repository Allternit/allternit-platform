---
name: plan
description: "Turn a goal into a step-by-step plan with owners, order, dates, risks and a way to know it is done. Use when someone asks for a plan, roadmap, project outline, checklist of steps, rollout, or how to get from A to B. Not for recording what happened (use meeting-notes) or for a formal written spec (use docs)."
version: 0.1.0
---

# Plan

Produce a plan someone can start on today: clear goal, ordered steps, named
owners, honest dates, and the risks that could break it.

## Get the inputs

Ask for what is missing, in one message, and only what changes the plan:

1. **Goal:** the result in one sentence, and how you would know it is done.
2. **Deadline or window:** a fixed date, or "as soon as possible."
3. **Constraints:** budget, people, tools, approvals, things that cannot change.
4. **Starting point:** what already exists, what is already decided.
5. **Who is involved:** owners and approvers, if known.

If the person wants a plan without answering, state your assumptions at the top.

## Build the plan

1. Write the goal and the success test. Success must be checkable: a
   number, a state, or a thing that exists.
2. List the major phases (3 to 6). Each phase ends in something concrete.
3. Break each phase into steps small enough to finish in a day or two.
   Each step has: a verb-first name, an owner (or "unassigned"), and the
   step it depends on.
4. Order by dependency. Mark what can run in parallel.
5. Put dates only where a real constraint exists, or estimate and mark them
   as estimates. Never invent precision.
6. Name the critical path: the chain of steps that sets the end date.
7. List the top risks (3 to 5): what could go wrong, how likely, what you
   would do about it, and the early sign it is happening.
8. List decisions and approvals needed, and who must make each.

## Output shape

```
**Goal:** ...
**Done when:** ...
**Assumptions:** ...

## Phases and steps
1. <Phase> (target: <date or estimate>)
   - [ ] <step> | owner | depends on | estimate

## Critical path
...

## Risks
| Risk | Likelihood | Response | Early sign |

## Decisions needed
- <decision>: <who>, by <date>
```

## Quality checks

- Could someone start step one without asking anything?
- Does every step have an owner or an explicit "unassigned"?
- Do the dates survive the dependencies?
- Is anything in the plan outside the stated goal? Cut it or mark it as new scope.

## Edge cases

- No deadline: ask for one, or give the plan in relative weeks and say the dates are open.
- No named owners: use roles, and list "Owner needed" for each.
- Budget or headcount unknown: plan to the smallest realistic version and show what changes at a bigger one.
- Steps that depend on an outside party (a vendor, a regulator): mark the dependency and the date you need an answer.
- The goal is too large for one plan: split into phases and detail only the first.
- Conflicting priorities: state the trade-off and ask the person to choose. Do not choose silently.

## Before you answer

- Every step has an owner (or "Owner needed"), a size and a done check.
- The first step can start today.
- The critical path is named, and you can say what slips if it slips.
- Risks list what you would do, not only what could go wrong.

Worked example: see [references/example.md](references/example.md).

## Do not

- Do not pad with generic steps ("kick off", "align stakeholders") unless they are real work here.
- Do not promise outcomes. Describe actions and checks.
- Do not treat estimates as commitments; label them.
