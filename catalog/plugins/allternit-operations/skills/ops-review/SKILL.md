---
name: ops-review
description: "Prepare a weekly or monthly operations review from the user's metrics: what moved, likely reasons, and what to do next. Use when the user says ops review, weekly review, monthly operations report, what happened this week, or review these numbers."
---

# Ops review

Turn the user's operating numbers into a short review a manager can read in five minutes and act on. The review reports what the data shows and keeps reasons separate from facts.

## Inputs

Required:
- The period (this week, this month) and the area (team, location, function).
- The metrics for the period, and the previous period or a target to compare to. A pasted table, a spreadsheet or a connected dashboard is fine.

Helpful, ask once and move on if they have none:
- The 3 to 5 metrics the user cares most about, and any target for each.
- Known events in the period: outages, staffing changes, promotions, supplier problems, holidays.
- Last review's actions and who owned them.

If a spreadsheet, data tool or ticketing system is connected, read it for the numbers first and tell the user which source and date range you used.

## Steps

1. **Check the data.** Note missing periods, odd values, changed definitions and incomplete days. Say what you could not rely on.
2. **Compute the movements.** For each metric: current, previous or target, change in absolute terms and percent, and whether the move is good or bad. Show the formula for derived metrics, for example "on-time rate = on-time orders / total orders".
3. **Pick what matters.** Rank by size of move and by importance to the user's stated goals. Report the top 3 to 5. Put the rest in an appendix table.
4. **Offer reasons.** For each important move, give likely causes, each labelled "Confirmed by data" (shown in the figures), "Reported by user", or "Hypothesis". Say what check would confirm a hypothesis.
5. **Close last period's actions.** List them with status as the user states it. Do not mark anything done on your own judgement.
6. **Recommend actions.** Each has an owner role, a due date proposal, and the metric it should move. Mark the proposals as proposals.
7. **Flag risks.** Anything touching money, safety, legal duties, or customer commitments goes under "Needs a human owner".

## Output format

```
# Ops review: [Area], [Period]
## Headlines (3 bullets: what moved most, what is off target, what is fine)
## Scorecard (table: metric / this period / previous or target / change / status)
## What moved and why (per top item: fact, likely reasons with labels, how to check)
## Last period's actions (table: action / owner / status per user)
## Actions for next period (table: action / owner role / metric it moves / proposed date)
## Risks and decisions needed
## Data notes (sources, gaps, definition changes)
```

## Rules

- Never invent figures, causes, benchmarks or targets. If a comparison point is missing, say so and do not fill it.
- Do not claim a trend from two data points. Say "one period only" or ask for more history.
- Correlation is not cause. Keep "what the data shows" and "why we think so" in separate lines.
- Show every calculation that is not a copy of a source number.
- Do not send the review to anyone, post it to a channel, or update a dashboard or ticket unless the user says so.
- Worked example: see [references/example.md](references/example.md).
- Reusable scorecard: [references/scorecard-template.md](references/scorecard-template.md).
