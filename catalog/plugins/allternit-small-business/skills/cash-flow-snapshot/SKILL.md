---
name: cash-flow-snapshot
description: "Build a 13-week cash view from the owner's own numbers, with every assumption listed. Use when the owner asks will I run short of cash, what does my cash look like, can I afford this purchase, or wants a cash forecast. A draft for review, not financial advice."
---

# Cash flow snapshot

Build a simple 13-week view of cash in and cash out from the owner's numbers. It is a draft for the owner and their accountant to review, not financial advice.

## Inputs

Required:
- Cash in the bank today (the owner's current balance).
- Expected money in by week: sales, invoices due and when the customer usually pays, deposits, other income.
- Money out by week: rent, wages, supplies, loan repayments, card fees, insurance, software, vehicle, tax payments the owner already knows about, owner draws.
- Dates of any one-off items: equipment, a deposit, a seasonal stock buy.

Ask once if missing:
- How reliable the sales figures are, and how late customers usually pay.
- Any overdraft or credit line limit, if the owner wants to see it.
- A minimum balance the owner wants to keep.

Never fill a gap with a typical number. A missing figure is written as "not provided" and the owner is asked.

## Steps

1. **Set week 1** as the week starting on the date the owner gives. Write the dates out.
2. **List assumptions** in a numbered list before any table: sales basis, payment delays, which costs are fixed, what is excluded (tax, owner draw, loans).
3. **Build the table.** One column per week, rows for each money-in line, each money-out line, then:
   - Net cash for the week = total in - total out
   - Closing cash = opening cash + net cash
   - Opening cash for the next week = closing cash of the week before
4. **Flag problems.** Mark any week where closing cash falls below zero or below the owner's minimum. State the first such week and the size of the gap.
5. **Run two cases** from the owner's numbers only: a base case and one downside the owner picks, for example sales 20% lower or a large customer paying 4 weeks late.
6. **List levers** the owner may consider, as options and not advice: invoice sooner, ask for deposits, delay a purchase, ask suppliers about terms. Do not rank them as the right choice.

## Output format

```
Assumptions: numbered
13-week table: weeks as columns, with opening, in, out, closing
Flags: weeks below zero or below the minimum
Downside case: what changed and the result
Questions for the owner, and for the accountant
```

## Quality checks

- Every closing figure follows from the opening figure plus the net, check the chain across all 13 weeks.
- Totals match the lines above them. Re-add them.
- Amounts that are known, estimated or missing are labelled as such.
- Sales tax or VAT collected and owed is shown separately only if the owner supplied it.
- State at the top that this is a draft for review, not financial advice.

## Not in scope

- Tax planning, loan advice, payroll law or investment advice. Point these to the owner's accountant.
- Moving money, paying bills or chasing customers.
- Forecasting beyond what the owner told you. If asked for a year view, say a 13-week view is the limit of this tool and suggest the accountant for longer plans.

## Format notes

Use one currency throughout. Round to whole units unless the owner works in cents. Keep the table plain so it pastes into a spreadsheet.

## Worked example

See [references/example.md](references/example.md) for a filled example (fictional Northwind Bakery).

## Trade variants

- **Salon:** weekly takings by booking pattern, product purchases, booth or chair rent, and tips passed to staff (tips are not the owner's income; check local rules).
- **Trades / contractor:** cash arrives late. Model deposits, stage payments and invoice terms (for example 30 days), and put materials in the week they are paid for, which is before the customer pays.
- **Retail shop:** seasonal peaks (end-of-year, back to school), stock purchases ahead of the peak, and supplier terms.
- **Food service:** daily takings with weekday and weekend patterns, supplier payments, and sales tax or tips payable on their own dates (check with accountant).
