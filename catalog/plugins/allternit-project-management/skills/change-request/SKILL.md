---
name: change-request
description: "When a request would change an agreed project's scope, time or cost: write the impact, options and a decision line for the approver. Use when the user says change request, scope change, can we add, they want X as well, or asks what a change would cost."
---

# Change request

Turn a request that changes the agreed plan into a one-page record the approver can decide on. The skill describes the change and its impact. It does not approve anything.

## Inputs

Required:
- The change in the requester's words, and who asked.
- The baseline it changes: charter, WBS, budget or the last approved plan.

Helpful, ask once:
- The reason or deadline behind the request.
- Who approves changes on this project (see the charter or RACI).
- Work already done that the change would affect.

If a tracker is connected, read the affected items and cite ids. If there is no baseline, say so and ask for one before estimating.

## Steps

1. **State the change.** One or two sentences, what is added, removed or altered. Separate the request from the solution the requester suggested.
2. **Check it against scope.** Is it in the charter's scope, out of scope, or not decided? If it is in scope, say so: it may not be a change at all.
3. **Assess impact on scope, time and cost.** Give each as a range with its assumption, such as "adds 3 to 6 working days if the supplier agrees". Mark unknowns instead of guessing. List the tasks and risks touched.
4. **Offer options.** At least: accept as asked, accept in a reduced form, defer, decline. Give the trade-off of each in one line. Include "accept and drop something else" when the budget or window is fixed.
5. **Recommend, if asked.** Say which option you would pick and why, labelled as a recommendation.
6. **Write the decision line.** Leave the decision blank for the approver: who decides, by when, and what happens to the plan if they approve.

## Output format

```
# Change request: [short title]
Requested by, date, baseline (document and version), status (draft)
## The change
## In scope? (in / out / not decided, with the charter line)
## Impact (table: area, effect as a range, assumption, confidence)
## Affected tasks and risks
## Options (table: option, impact, trade-off)
## Recommendation (only if asked)
## Decision (approver, due date, decision: blank, date: blank)
```

## Quality checks

- Every impact figure is a range with an assumption, or marked unknown.
- The request is separate from the proposed solution.
- The baseline named is the one the numbers are measured against.
- Changes to other tasks, owners and risks are listed, not implied.

## Rules

- Never promise a date or a cost. Estimates are ranges, and the approver decides.
- Do not mark a change approved, update the plan or edit the tracker unless the user says so.
- New scope is a change request, never absorbed into the plan quietly.
- If the request is outside the project's authority, say who has to approve it.
