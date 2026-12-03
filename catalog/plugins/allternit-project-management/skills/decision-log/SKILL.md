---
name: decision-log
description: "Record a project decision: context, options, the decision, owner and revisit date. Use when the user says log this decision, decision record, we decided, write down why we chose, or asks what was decided and why."
---

# Decision log

Keep a short, dated record of each decision, so that later nobody has to guess why it was made. One record per decision.

## Inputs

Required:
- The decision, or the question being decided.
- Who made it, or who must make it, and the date.

Helpful, ask once:
- The options that were considered and why the others lost.
- The facts the decision relied on, with sources.
- Who it affects.

If meeting notes, chat or a tracker are connected or pasted, read them for the context and the wording of the decision. Quote people accurately, do not paraphrase a decision into something stronger.

## Steps

1. **Find the decision.** Separate what was decided from what was discussed. If nothing was decided, record it as open and say what is needed.
2. **Write the context.** What forced the decision now, the constraints, and what is known and unknown. Keep it to a short paragraph.
3. **List the options.** At least two, including "do nothing" where it is real. One line each on the main benefit and cost.
4. **Record the decision.** One sentence in plain words, with the reason.
5. **Name the owner and the people informed.** The owner carries out the decision and is the contact if it needs to change.
6. **Set a revisit date.** When this should be looked at again, or the event that triggers it, such as a supplier quote or a budget review. If none applies, write "no revisit planned" and why.
7. **Note the consequences.** What changes in the plan, tasks, risks or budget, and where those changes need to be made.

## Output format

```
# Decision DL-[n]: [title]
Date, status (open | decided | superseded by DL-n), decided by
## Context
## Options (table: option, benefit, cost)
## Decision
## Reason
## Owner and informed (owner, informed, how they were told)
## Consequences (what changes, where)
## Revisit (date or trigger)
```

When asked for the log as a whole, return a table: id, date, title, status, owner, revisit date.

## Quality checks

- The decision sentence could be read alone and still make sense.
- Every option has a cost as well as a benefit.
- The owner is a named person or role, not "the team".
- The revisit date is a date or a named trigger.

## Rules

- Do not invent a decision, owner or reason. Mark unknowns and ask.
- Do not record someone as having agreed unless the notes show it.
- Do not edit earlier records. Supersede them with a new one that points back.
- Do not post to a tracker or doc unless the user says so. Show the draft first.
- For a decision note aimed at executives or customers, use the stakeholder-comms skill in the Product plugin.
