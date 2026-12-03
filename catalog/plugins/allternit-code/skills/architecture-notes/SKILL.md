---
name: architecture-notes
description: "Write a design note or architecture decision record that states the problem, the options, the decision, and the trade-offs, so the reasoning survives. Use when someone has made or must make a technical choice, asks for a design doc, an ADR, or to document how a system is built and why."
version: 0.1.0
---

# Architecture notes

Record a technical decision so a new engineer, or you in six months, can see
what was decided, why, and what would make it worth revisiting.

## Inputs

- The problem or system in question.
- What is already decided, and what is still open.
- Constraints: deadlines, budget, team skills, existing systems, compliance,
  load, data size.
- Any options already considered, and who the decision-maker is.

If the decision is not made yet, write a proposal and mark its status as
"Proposed". Never write a decision as made when it is not.

## Steps

1. **State the problem** in two to four sentences, from the point of view of
   what is hard or broken today. Do not start with the solution.
2. **List the requirements and constraints** that shape the choice. Separate
   must-haves from nice-to-haves. Put numbers on load, size and latency when
   they are known, and mark estimates as estimates.
3. **Lay out two to four real options**, including "do nothing" or "keep what
   we have" when it is possible. For each: how it works in two lines, what it
   costs, what it risks.
4. **Compare on the criteria that matter here**, in a short table. Use the
   same criteria for every option.
5. **State the decision** and the reasons it wins on this team's constraints.
   Say what you are giving up.
6. **Write the consequences:** what becomes easier, what becomes harder, what
   must now be built or migrated, what new risks appear.
7. **Name the triggers to revisit:** the change in load, cost, team or
   product that would reopen this.
8. **Add the open questions** and who owns each.

## Rules

- Write from facts in the code, tickets and conversations you were given.
  Mark any claim you could not check as an assumption.
- Do not hide the best alternative. A note that makes the losing option look
  silly will not be trusted.
- Do not pad. A decision record fits on one to two pages.
- Date it, give it a status (Proposed, Accepted, Superseded), and link the
  note it replaces.
- Use plain words. Draw a diagram of the real components only when it
  shortens the text.
- Do not make the decision for the team. Present a recommendation as a
  recommendation.

## Output shape

```
# <Short title of the decision>
Status: <Proposed | Accepted | Superseded by ...>   Date: <date>   Owner: <name>

## Problem
## Constraints
## Options
### A. <name>
### B. <name>
## Comparison
| Criterion | A | B |
| --- | --- | --- |
## Decision
## Consequences
## Revisit when
## Open questions
```

## Check before sending

- A reader who was not in the room can follow why this was chosen.
- Each option has a cost and a risk written down.
- The "revisit when" line names a concrete signal.

## Reference

- `references/example.md`: architecture notes with a Mermaid diagram, in the fictional repo northwind-orders (TypeScript and Python). Match its shape, not its content.
