---
name: reconciliation
description: "Reconcile a GL balance to a subledger, bank statement or third-party source and classify the reconciling items. Use when the user says reconcile this account, bank rec, subledger to GL, intercompany rec, or why do these balances not match."
---

# Reconciliation

This is a draft for your review, not financial, accounting or tax advice. Draft for review, not advice. A qualified accountant must review the output before anyone relies on it, posts it, files it or shares it outside the company. Nothing here is filed, paid, posted or sent.

Compare two sources of the same balance, explain the difference, and list reconciling items with their age and suggested next step. Cash, accounts receivable, accounts payable, fixed assets, accruals, intercompany and prepaids all follow the same pattern.

## Inputs

Check connected apps (accounting system, ERP, data warehouse, spreadsheets, email) first and read what you can before asking. Then ask once for what is still missing:

- Account or balance to reconcile, and the period end date.
- The two sources: GL balance and the subledger, bank statement or third-party report, with the as-of date for each.
- Transaction detail for each source if available (export or paste).
- Prior-period reconciliation, so open items can be aged.
- Accounting standard (US GAAP or IFRS), materiality threshold, and chart of accounts if not in the data.

If the user has no data to share, say what you need and stop. Do not fill gaps with example numbers.

## Steps

1. Confirm both balances are at the same date and in the same currency. If not, stop and say what must be aligned.
2. Compute the unadjusted difference: GL balance minus source balance. Show both inputs and the subtraction.
3. Match transactions between the two sources: exact on amount and reference first, then amount and date within a stated tolerance, then grouped matches (one to many). List what each pass matched.
4. Classify every unmatched item: timing difference (outstanding check, deposit in transit, cut-off), error (wrong amount, duplicate, wrong account), or unexplained.
5. Build the roll-forward: adjusted source balance = source balance plus or minus timing items. Adjusted GL balance = GL balance plus or minus proposed corrections. The two adjusted balances should agree; show any remaining gap.
6. Age open items from the prior reconciliation. Flag anything older than 30, 60 and 90 days, and any item that was open last period and is still open.
7. For corrections, describe a proposed adjusting entry in words and amounts only. Use the journal-entry-prep skill if the user wants a full draft entry. Do not post it.
8. Write the summary and the list of questions the reviewer or preparer must answer.

## Output format

```
# Reconciliation (draft for review): [account], [period end]
Standard: [GAAP/IFRS]   Materiality used: [amount, source]
## Summary: GL balance, source balance, difference, unreconciled remainder
## Roll-forward (table with formula column)
## Matched items (count, total, method)
## Reconciling items (table: ref / date / amount / type / age / proposed action)
## Proposed corrections (words and amounts, not posted)
## Items for the accountant
## Open questions and sources
```

## Rules

- Never invent figures. If a number is not in the data you were given or in a connected app, write "not provided" and ask for it.
- Show the source of every number (file, tab, account, report, date) and the formula used, so the reviewer can re-perform it.
- Flag materiality. Ask the user for their threshold; if they have none, say which default you used and why, and label it an assumption.
- Flag every item that needs a qualified accountant: estimates, judgments, unusual or one-time items, tax questions, related parties, anything near a threshold.
- Follow the user's chart of accounts, entity structure and accounting standard (US GAAP or IFRS). If the standard is unknown, ask which one before you classify or conclude anything.
- Do not present output as final. Label it "Draft for review". Do not post to a ledger, file, pay, approve or send anything; the user does that.
- An unreconciled remainder is reported as unreconciled. Never plug it to make the rec balance.
- A timing item needs a date it is expected to clear. If you cannot find one, treat it as unexplained.
- Do not net opposite-signed items to hide them. Show gross.
