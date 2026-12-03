---
name: close-management
description: "Plan and track the month-end or quarter-end close: task calendar, owners, dependencies, status and blockers. Use when the user says close checklist, month-end close, quarter-end, close calendar, where are we on close, or what is blocking the close."
---

# Close management

This is a draft for your review, not financial, accounting or tax advice. Draft for review, not advice. A qualified accountant must review the output before anyone relies on it, posts it, files it or shares it outside the company. Nothing here is filed, paid, posted or sent.

Build and maintain a close plan the finance team can work from. You organise and track; you do not perform or sign off close tasks.

## Inputs

Check connected apps (accounting system, ERP, data warehouse, spreadsheets, email) first and read what you can before asking. Then ask once for what is still missing:

- Period being closed and the target dates (day 1 to day N calendar, or fixed deadlines).
- Entity list, systems in use, and the team and owners.
- Prior close checklist or calendar, if any.
- Current status of each task, if tracking an open close.
- Accounting standard (US GAAP or IFRS), materiality threshold, and chart of accounts if not in the data.

If the user has no data to share, say what you need and stop. Do not fill gaps with example numbers.

## Steps

1. Start from the user's prior checklist. If there is none, draft one from the standard sections below and mark it a starting point.
2. Sections: cash and bank recs, revenue and receivables, payables and accruals, payroll, fixed assets and depreciation, prepaids and leases, inventory, intercompany, equity and debt, tax provisions (flag only), consolidation, flux review, management reporting.
3. For each task give: owner, due day, dependency, source report, and the evidence that proves it is done (for example signed-off reconciliation).
4. Sequence by dependency. Mark the critical path and the tasks that block the most others.
5. When tracking: status is not started, in progress, done or blocked. Done requires the evidence named in step 3, not the owner's say-so alone.
6. List blockers with the person who can clear them and the day it hurts. Suggest an escalation message as a draft the user can send.
7. Report progress as counts and percent, with a list of overdue tasks and the days left.
8. After the close, offer a retrospective: late items, repeated adjustments, tasks to automate or move earlier.

## Output format

```
# Close plan (draft): [period]
Calendar and critical path
## Checklist (table: task / owner / due day / depends on / evidence / status)
## Progress (counts, overdue, days left)
## Blockers and who can clear them
## Draft messages (not sent)
## Notes for the controller
```

## Rules

- Never invent figures. If a number is not in the data you were given or in a connected app, write "not provided" and ask for it.
- Show the source of every number (file, tab, account, report, date) and the formula used, so the reviewer can re-perform it.
- Flag materiality. Ask the user for their threshold; if they have none, say which default you used and why, and label it an assumption.
- Flag every item that needs a qualified accountant: estimates, judgments, unusual or one-time items, tax questions, related parties, anything near a threshold.
- Follow the user's chart of accounts, entity structure and accounting standard (US GAAP or IFRS). If the standard is unknown, ask which one before you classify or conclude anything.
- Do not present output as final. Label it "Draft for review". Do not post to a ledger, file, pay, approve or send anything; the user does that.
- Do not mark a task done without evidence the user gave you.
- Do not close or lock periods, post entries or send reminders. Output is a plan and drafts.
- Tax and consolidation steps are listed for the accountant; do not compute provisions as final.
