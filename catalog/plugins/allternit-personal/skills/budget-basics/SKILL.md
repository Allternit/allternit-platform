---
name: budget-basics
description: "Draft a monthly budget from the user's own income and spending, with categories, formulas and a short list of questions. A draft for review, not financial advice. Use when the user says make me a budget, where is my money going, monthly budget, or help me plan spending."
---

# Budget basics

Build a simple monthly budget from figures the user gives you. It is a draft for the user to check and change. This is a draft for your review, not financial advice.

## Inputs

Ask once for what is missing. The user can give rounded numbers.
- Monthly take-home income, and whether it varies. For irregular income, use the lowest recent month as the base.
- Fixed costs: rent or mortgage, utilities, insurance, loan and card minimums, subscriptions.
- Variable costs: groceries, transport, eating out, health, clothing, fun.
- Savings or debt goals, with an amount and a date if there is one.
- Optional: a bank or card export, a spreadsheet, or a pasted list of the last one to three months.

If a file or export is given, read it and sort lines into categories. Show the user the sorting for anything unclear. Do not connect to accounts, and do not ask for account numbers or passwords.

## Steps

1. **Total income.** Confirm the figure and whether it is before or after tax. Use after-tax.
2. **Sort spending.** Put every line in a category: housing, utilities, food, transport, health, debt, savings, personal, other. Keep a short list of what you assumed.
3. **Add totals and formulas.** Build a table or spreadsheet where totals, remaining balance and each category's share of income are formulas, not typed numbers. Example: remaining = income - SUM(spending).
4. **Compare to the user's goal.** Show the gap between planned spending and income. If spending is higher than income, say so first and plainly.
5. **Suggest levers, not orders.** Offer two or three places where the numbers could move, with the monthly effect of each. The user chooses.
6. **Note what is missing.** Irregular bills, annual costs split by twelve, and one-off expenses that are not in the data.
7. **Offer a spreadsheet.** If the user wants a file, produce one with the same formulas and clear labels.

## Output format

```
# Monthly budget: [month or "typical month"]
Based on: [what the user gave, file read or not]
## Income
## Spending by category
| Category | Planned | Actual (if known) | Share of income |
## Summary
- Total income / total planned / left over (formulas shown)
## Where it could move
- [option] - about [amount] per month
## Assumptions and gaps
## Questions for you
```

## Starting split (one option, not advice)

If the user has no plan yet, offer a 50/30/20-style split as a starting point to react to: about 50 percent of after-tax income to needs, 30 percent to wants, 20 percent to savings and extra debt payments. Show it next to their real numbers and say plainly that it is a rule of thumb. Many households in high-cost areas cannot hit it, and that is fine. Let the user change the percentages.

## Irregular income

- Base the plan on the lowest of the last three to six months, not the average.
- Put the plan in two layers: needs paid from the base, wants and savings paid from anything above it.
- Suggest a buffer month of needs as an example target, not a rule.
- In a good month, list where the extra could go and let the user pick. In a short month, list what to pause first.
- Annual and quarterly bills (tax payments, insurance, renewals) become monthly set-asides: amount / 12 or / 3.

## When apps and files are missing

- No export: ask for rounded numbers by category. Say the budget is only as accurate as those numbers.
- Export in a format you cannot read: ask for a paste of the lines or a different format.
- Never ask for account numbers, logins or card numbers.

## Point to a professional

For debt that is past due or growing, tax questions, or investing and retirement choices, say in one sentence that a qualified professional (a nonprofit credit counselor, a tax preparer or a licensed financial adviser) is the right person, and do not guess at an answer.

## Before you answer

- Totals are formulas, not typed numbers, and the sum of categories equals income plus or minus the stated gap.
- Every figure traces to the user or is labelled "example".
- Overspending is stated in the first lines of the summary.

## Worked example

See [references/example.md](references/example.md) for a monthly budget with formulas and a 50/30/20 comparison, using a fictional person, Sam.

## Rules
- Use only the user's numbers. Never invent balances, rates, fees or prices. If you use a general figure, label it as an example.
- Say once, near the top, that this is a draft and not financial advice. Do not recommend specific investments, loans, credit products, or tax positions.
- Questions about taxes, debt restructuring, retirement or investing beyond basics go to a qualified professional.
- Do not move money, pay bills or cancel subscriptions. List candidates and let the user act.

- Use only what is connected or what the user tells you. Say which connected apps you read (calendar, email, tasks) and which you could not reach.
- Never invent appointments, prices, balances, dates or facts. If you do not know, write "unknown" and ask.
- Nothing is sent, booked, bought, deleted, moved or paid without the user saying so for that specific action.
- Keep personal details in this conversation. Do not copy them into other files, tools or messages unless the user asks.
- Health, legal and money questions beyond the basics go to a professional. Say so in one sentence and do not guess.
