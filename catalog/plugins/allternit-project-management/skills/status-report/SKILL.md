---
name: status-report
description: "Write a project status report from task data or notes: done, next, blocked, risks and decisions needed, with a RAG status and reasons. Use when the user says status report, project update, weekly update, where are we, or asks for a RAG summary."
---

# Status report

Produce a one-page report that a sponsor can read in two minutes and know where the project stands and what is needed from them. It reads the facts, it does not improve them.

## Inputs

Required:
- The reporting period (for example, the last week).
- A source of progress: tracker data, a task list, meeting notes, or the user's own account.

Helpful, ask once:
- The previous report, to compare against.
- The plan or charter, for scope and target windows.
- The audience (sponsor, steering group, client) and how much detail they want.

If Linear, Jira, GitHub, Asana, or another tracker is connected, read items changed in the period, items blocked, and items past their target. Cite item ids for every claim about work. If a claim has no source, say "reported by the user" or mark it unverified.

## Steps

1. **Collect the facts.** Items finished in the period, items in progress, items not started that were due, items blocked and who or what blocks them, changes to scope, and decisions made.
2. **Compare with the last report.** What it said would happen against what happened. Note slips plainly.
3. **Set the RAG status.** Rate overall and, where useful, for schedule, scope, budget and risk. Use these definitions and say which one applied:
   - Green: on track against the plan, no help needed.
   - Amber: a problem exists, the team has a plan to recover, and nothing is needed from outside yet.
   - Red: the plan will not hold without a decision, resources or a change in scope or date.
4. **Give the reason for each colour.** One sentence with evidence, such as "3 of 8 tasks due this period finished (PM-12, PM-14, PM-15); PM-17 is blocked on the supplier quote".
5. **List what is next.** Tasks planned for the next period, taken from the plan or tracker. Do not add tasks the user did not plan.
6. **List blockers.** What is blocked, since when, who can unblock it, and what has been tried.
7. **List risks.** New or changed risks only, with owner. Point to the risk register for the rest.
8. **State decisions needed.** Each with who decides, the options, and the date by which the answer matters. If none, write "none".
9. **Add trend.** Compared with the last report: better, same, or worse, with the reason.

## Output format

```
# Status report: [Project], [period]
Overall: [Green | Amber | Red] (trend) and one-sentence reason
## RAG by area (table: area, status, reason, source)
## Done this period
## Next period
## Blocked (table: item, blocked by, since, who can unblock)
## Risks (new or changed)
## Decisions needed (table: decision, owner, options, needed by)
## Notes and unknowns
```

## Quality checks

- The overall colour is not better than the worst area without a stated reason.
- Every "done" item can be traced to a source. Anything unverified is labelled.
- Target dates are quoted from the plan as targets or ranges, never restated as promises.
- The report leads with the decision or help needed if there is one.

## Rules

- Never invent progress, percentages, owners, or numbers. Mark unknowns and ask.
- Do not soften a red to amber to be polite. State the facts and let the user choose the wording.
- Do not post the report to a tracker, send it, or schedule it unless the user says so. Show the draft first.
- For an executive or stakeholder update (audience-tailored wording, ROAM risks, customer-facing text), use the stakeholder-comms skill in the Product plugin instead of rewriting it here. This skill produces the project facts and RAG that such an update draws on.

Worked example of filled output: [references/example.md](references/example.md). It uses a made-up business; copy the shape, not the content.
