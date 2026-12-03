---
name: process-map
description: "Map a business process as it runs today and as it could run, then find handoffs, waits and rework. Outputs a Mermaid flowchart plus a table. Use when the user says map this process, where does it get stuck, why is this slow, current state versus future state, or find the bottleneck."
---

# Process map

Show how work actually moves, where it waits, and what could change. The map describes what the user tells you. It is not a guess at how the industry usually does it.

## Inputs

Required:
- The process name, plus where it starts and where it ends.
- The steps as the user knows them, in any order.

Helpful, ask once and move on if they have none:
- Who does each step (roles are enough).
- Rough time per step and wait time between steps. Any figures come from the user.
- How often rework or errors happen, and what causes them.
- A goal: faster, cheaper, fewer errors, less hand-off.

If a ticketing tool, spreadsheet or documents are connected, read them for real timestamps and statuses before asking for estimates.

## Steps

1. **Fix the boundaries.** Name the trigger (what starts it) and the end state (what "done" means). Ask if either is unclear.
2. **Build the as-is map.** List steps in order. For each: owner, tool, time worked, time waiting. Mark decisions as yes/no branches and show loops where work returns to an earlier step.
3. **Mark the problem types.** Tag each step or link as one of: handoff (work changes owner), wait (work sits), rework (work repeats), approval, manual copy between systems.
4. **Find the largest waits and loops.** Rank by total elapsed time if the user gave figures. If not, rank by count of handoffs and loops and say the ranking is qualitative.
5. **Propose the to-be map.** Remove, merge, automate or reorder steps. Each change must say which problem it fixes. Do not add steps the user did not describe unless you label them "Proposed".
6. **List what is needed to make it happen.** Owners to agree, tool changes, training. Do not make changes yourself.

## Output format

```
# Process map: [Process name]
Trigger / End state / Owner / Data source (user, document, system)
## As-is flowchart (Mermaid, flowchart TD, one node per step, owner in the label)
## As-is table (# / Step / Owner / Tool / Work time / Wait time / Problem type)
## Findings (top 3 to 5: handoffs, waits, rework, with the evidence for each)
## To-be flowchart (Mermaid, changed nodes marked "Proposed")
## Change table (Change / Problem it fixes / Effort (low, medium, high, user to confirm) / Owner needed)
## Assumptions and unknowns
```

Mermaid rules: use `flowchart TD`, plain-text labels with no special characters, short node ids, and decision nodes written as `id{Question?}`.

## Rules

- Never invent times, volumes, costs or savings. If the user gave none, leave the cells as "unknown" and say what to measure.
- If you show a time saved, show the formula and the inputs, for example "waits removed: 2 days x 20 orders a month = 40 order-days".
- Flag steps that touch money, safety, legal duties or personal data for a human owner before suggesting they be changed or automated.
- Do not change a workflow, rule or automation in any connected app. Describe the change and let the user decide.
- Keep the Mermaid under about 25 nodes. If the process is bigger, split it into sub-maps and say so.
- Offer /sop for any step the user wants written up in detail.
- Worked example: see [references/example.md](references/example.md).
