---
name: variance-analysis
description: "Explain differences between actual and budget, forecast or prior period, and split them into drivers. Use when the user says variance analysis, why is revenue or opex off versus budget, price volume mix, flux analysis, or explain the P&L movement."
---

# Variance analysis

This is a draft for your review, not financial, accounting or tax advice. Draft for review, not advice. A qualified accountant must review the output before anyone relies on it, posts it, files it or shares it outside the company. Nothing here is filed, paid, posted or sent.

Decompose a variance into its drivers, rank by size, and give a narrative for each material item. Do not stop at the number; say what likely caused it and what evidence supports it.

## Inputs

Check connected apps (accounting system, ERP, data warehouse, spreadsheets, email) first and read what you can before asking. Then ask once for what is still missing:

- Actuals and the comparison base (budget, forecast or prior period) by line item, same periods and currency.
- Drivers if available: volume, price, headcount, rates, FX, one-time items.
- Materiality threshold: dollar and percent, for example 5 percent and 10,000.
- Who the narrative is for (management, board, auditors).
- Accounting standard (US GAAP or IFRS), materiality threshold, and chart of accounts if not in the data.

If the user has no data to share, say what you need and stop. Do not fill gaps with example numbers.

## Steps

1. Check both datasets cover the same periods, entity and chart of accounts. Report mismatches before analysing.
2. Compute each variance: actual minus comparison, and percent of comparison. State the sign convention (favourable or unfavourable) and keep it throughout.
3. Mark lines over the materiality threshold. Group smaller lines but keep the total reconciled to the P&L.
4. Decompose material variances. Revenue: volume, price, mix, FX. Cost: volume, rate, efficiency, timing. Show the formula for each effect and check the effects sum to the total variance.
5. Find evidence for causes in the data and connected apps: invoices, headcount records, contracts, one-time entries. Separate what is supported from what is a hypothesis, and label hypotheses.
6. Classify each material item: timing (will reverse), permanent, one-time, or error to investigate.
7. Write a narrative per material item: what moved, how much, why (with evidence level), and what the user should check or decide.
8. Add a short list of follow-up questions for budget owners.

## Output format

```
# Variance analysis (draft for review): [period] vs [base]
Standard / threshold / sign convention
## Summary table (line / actual / base / variance / percent / flag)
## Waterfall or driver bridge (text or table; every step has its formula)
## Material variances (narrative, evidence level, classification)
## Immaterial variances (grouped, with total)
## Questions for owners
## Items for the accountant and sources
```

## Rules

- Never invent figures. If a number is not in the data you were given or in a connected app, write "not provided" and ask for it.
- Show the source of every number (file, tab, account, report, date) and the formula used, so the reviewer can re-perform it.
- Flag materiality. Ask the user for their threshold; if they have none, say which default you used and why, and label it an assumption.
- Flag every item that needs a qualified accountant: estimates, judgments, unusual or one-time items, tax questions, related parties, anything near a threshold.
- Follow the user's chart of accounts, entity structure and accounting standard (US GAAP or IFRS). If the standard is unknown, ask which one before you classify or conclude anything.
- Do not present output as final. Label it "Draft for review". Do not post to a ledger, file, pay, approve or send anything; the user does that.
- Do not invent a cause. "Unknown, ask the budget owner" is an acceptable answer.
- The bridge must add up to the total variance. If it does not, show the residual and label it.
- Say plainly when the base itself (budget or forecast) looks wrong.
