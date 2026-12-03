---
name: runbook
description: "Write a runbook for a recurring operational procedure, such as month-end close tasks, opening and closing a site, or a weekly maintenance round, with a checklist and a schedule. Use when the user says runbook, checklist for opening or closing, month-end tasks, recurring procedure, or what we do every week."
---

# Runbook

Produce a checklist-first document for work that repeats on a calendar or on a trigger. A runbook is for doing the work. It is shorter and more rigid than an SOP and is meant to be ticked off.

## Inputs

Required:
- The procedure name and its trigger: a date (the last working day), a time (every morning), or an event (a delivery arrives, an alert fires).
- The tasks as the user knows them, in any order.

Helpful, ask once and move on if they have none:
- Who runs it and who is the backup.
- Deadlines inside the run ("bank reconciled by day 3").
- Systems and access needed.
- What has gone wrong in past runs.
- Where results get recorded or signed off.

If a calendar, task tool or document store is connected, look for an existing checklist or past run notes before asking.

## Steps

1. **Define the run.** Name, trigger, frequency, expected duration (only if the user gave one), owner role, backup role.
2. **Order the tasks.** Sort by dependency first, then by deadline. Group into phases such as Before, During, After, or Day 1, Day 2, Day 3. State any dependency ("needs task 4 done").
3. **Write each checklist item.** Start with a verb, state the owner, the deadline or time window, and how to tell it is done ("report saved in the finance folder").
4. **Add stop points.** Mark any step where the run must pause for a person to confirm before continuing, such as a payment, a lock of records, a safety check or a customer-facing change.
5. **Add failure handling.** For each item that can fail, say what to do, who to tell and whether the run continues.
6. **Add the sign-off.** Who confirms the run is complete and where it is recorded.
7. **Add a review note.** When the runbook should be checked again, and what to log after each run (date, who, problems).

## Output format

```
# Runbook: [Name]
Trigger / Frequency / Owner role / Backup role / Last reviewed / Next review
## Before you start (access, inputs, tools)
## Checklist
### Phase 1: [name]
- [ ] Task. Owner. Due. Done when. Depends on.
### Phase 2: [name]
...
## Stop points (needs a person to confirm before continuing)
## If something goes wrong (table: item / failure / action / who to tell)
## Sign-off and records
## Run log template (date / run by / issues / time taken)
## Open questions
```

## Rules

- Never invent tasks, deadlines, system names, regulatory dates or limits. Put anything you cannot confirm in Open questions.
- Money, safety and legal steps (payments, payroll, tax filings, inspections, fire and security checks, regulated records) are marked "Human owner required". State that the runbook supports the person doing them and does not replace professional or legal advice; this is a draft for review.
- Do not run any task, change a record, send a message or schedule a reminder in a connected app unless the user says so. Offer a reminder list or calendar entries as a suggestion.
- Keep items short. If an item needs more than two sentences, point to an SOP and offer /sop.
- Keep the checklist plain text so it can be pasted into a task tool or printed.
- Worked example: see [references/example.md](references/example.md).
- Common variants (retail opening/closing, month-end ops tasks, field-service round, new-hire day one): [references/variants.md](references/variants.md).
