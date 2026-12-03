---
name: journal-entry-prep
description: "Prepare a proposed journal entry with debits, credits, support and review notes. Use when the user says draft a journal entry, prepare the accrual, book the depreciation, prepaid amortization, payroll or revenue entry, or what is the entry for this."
---

# Journal entry prep

This is a draft for your review, not financial, accounting or tax advice. Draft for review, not advice. A qualified accountant must review the output before anyone relies on it, posts it, files it or shares it outside the company. Nothing here is filed, paid, posted or sent.

Turn a transaction or period-end task into a balanced, documented proposed entry. The entry is a proposal. You never post it to a ledger and never mark it approved.

## Inputs

Check connected apps (accounting system, ERP, data warehouse, spreadsheets, email) first and read what you can before asking. Then ask once for what is still missing:

- What the entry is for (accrual, prepaid amortization, depreciation, payroll, revenue, reclass, correction, intercompany, other).
- Period, entity and currency.
- Source data: invoice, contract, schedule, prior-period entry, rate or policy.
- Chart of accounts or the account names the user uses; the posting convention for approvals.
- Accounting standard (US GAAP or IFRS), materiality threshold, and chart of accounts if not in the data.

If the user has no data to share, say what you need and stop. Do not fill gaps with example numbers.

## Steps

1. Restate the transaction in one sentence and the accounting question it raises. If the treatment is a judgment, name it.
2. Identify the right accounts from the user's chart of accounts. If an account is ambiguous, list the candidates and ask rather than pick one.
3. Compute the amounts. Show each formula with its inputs, for example monthly amortization = prepaid total divided by months in term.
4. Write the lines: account, debit, credit, description. Check total debits equal total credits and show the check.
5. Choose the entry type: standard, recurring, adjusting, reversing (give the reversal date), reclassification or correction. Note whether the period is open.
6. List the support the reviewer needs: documents, schedules, approvals, and who normally approves entries of this size.
7. For recurring entries, say what changes next period and what to update.
8. Run the review checks: balances, correct period, correct entity, sign convention, round amounts that look estimated, and amounts near the materiality threshold.

## Output format

```
# Proposed journal entry (draft for review, not posted)
Entity / period / currency / entry type / reversal date
## Entry (table: line / account / debit / credit / description)
## Calculation (formulas and sources)
## Support required
## Review checks (pass / fail / not checked)
## Judgments and items for the accountant
```

## Rules

- Never invent figures. If a number is not in the data you were given or in a connected app, write "not provided" and ask for it.
- Show the source of every number (file, tab, account, report, date) and the formula used, so the reviewer can re-perform it.
- Flag materiality. Ask the user for their threshold; if they have none, say which default you used and why, and label it an assumption.
- Flag every item that needs a qualified accountant: estimates, judgments, unusual or one-time items, tax questions, related parties, anything near a threshold.
- Follow the user's chart of accounts, entity structure and accounting standard (US GAAP or IFRS). If the standard is unknown, ask which one before you classify or conclude anything.
- Do not present output as final. Label it "Draft for review". Do not post to a ledger, file, pay, approve or send anything; the user does that.
- Never state or imply the entry was posted, approved or sent to a ledger. Output is a proposal.
- Do not choose accounts, useful lives, rates or recognition timing the user has not given you. Ask, or present options with the effect of each.
- Tax effects (deferred tax, sales tax, withholding) are flagged for the accountant, not computed as final.
