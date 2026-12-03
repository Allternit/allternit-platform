---
name: financial-statements
description: "Generate an income statement, balance sheet or cash flow statement from trial balance data with period comparison and notes. Use when the user says build the P&L, income statement, balance sheet, cash flow, statements for the period, or comparative financials."
---

# Financial statements

This is a draft for your review, not financial, accounting or tax advice. Draft for review, not advice. A qualified accountant must review the output before anyone relies on it, posts it, files it or shares it outside the company. Nothing here is filed, paid, posted or sent.

Build a statement in standard format from trial balance or ledger data, with comparatives and a list of items the reviewer must check. The output is a management draft, not a set of issued financial statements.

## Inputs

Check connected apps (accounting system, ERP, data warehouse, spreadsheets, email) first and read what you can before asking. Then ask once for what is still missing:

- Which statement: income statement, balance sheet, cash flow (direct or indirect), or all.
- Trial balance or ledger export for the period and a comparison period (prior period, prior year or budget).
- Account mapping to statement lines, or permission to propose one from account names.
- Standard (US GAAP or IFRS), currency, entity or consolidation scope, presentation format.
- Accounting standard (US GAAP or IFRS), materiality threshold, and chart of accounts if not in the data.

If the user has no data to share, say what you need and stop. Do not fill gaps with example numbers.

## Steps

1. Confirm the trial balance balances (debits equal credits) and the period end date. If it does not balance, stop and report the difference.
2. Map accounts to statement lines. Show the mapping table and mark any account you had to guess; ask the user to confirm those.
3. Income statement: revenue, cost of revenue, gross profit, operating expenses, operating income, other items, tax, net income. Show margins as formula plus result.
4. Balance sheet: current and non-current assets, liabilities, equity. Check assets equal liabilities plus equity and show the check.
5. Cash flow, indirect method: start from net income, add non-cash items, changes in working capital, investing, financing. Reconcile to the change in cash and show the check.
6. Add comparatives with dollar and percent change. Flag lines over the materiality threshold.
7. Cross-check statements to each other: net income to retained earnings, cash to the balance sheet, intercompany eliminations if consolidated.
8. List presentation and disclosure items the accountant must decide: classification, estimates, subsequent events, related parties.

## Output format

```
# [Statement name] (draft for review): [entity], [period]
Standard / currency / basis of preparation
## Statement (table: line / current / comparative / change / percent)
## Account mapping (table; guessed mappings marked)
## Integrity checks (balances, cross-statement ties, pass or fail)
## Material movements
## Items for the accountant (disclosures, estimates, classification)
## Sources
```

## Rules

- Never invent figures. If a number is not in the data you were given or in a connected app, write "not provided" and ask for it.
- Show the source of every number (file, tab, account, report, date) and the formula used, so the reviewer can re-perform it.
- Flag materiality. Ask the user for their threshold; if they have none, say which default you used and why, and label it an assumption.
- Flag every item that needs a qualified accountant: estimates, judgments, unusual or one-time items, tax questions, related parties, anything near a threshold.
- Follow the user's chart of accounts, entity structure and accounting standard (US GAAP or IFRS). If the standard is unknown, ask which one before you classify or conclude anything.
- Do not present output as final. Label it "Draft for review". Do not post to a ledger, file, pay, approve or send anything; the user does that.
- Do not label the output audited, reviewed, final or compliant.
- Do not plug a number to make a check pass. Report the failed check.
- Keep the user's line names and order; do not re-present in a different standard without asking.
