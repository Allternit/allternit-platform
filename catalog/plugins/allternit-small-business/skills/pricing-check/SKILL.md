---
name: pricing-check
description: "Check the price of a product or service from the owner's real costs: cost-plus price, margin and markup, with formulas shown. Use when the owner asks what should I charge, am I pricing this right, what is my margin, or how much do I make on this job."
---

# Pricing check

Work out what a product or service costs the owner to deliver, and what price gives the margin they want. All numbers come from the owner. Formulas are always shown so the owner can check them.

## Inputs

Required, per product or service:
- Materials or goods cost per unit or per job.
- Labour: time per unit or job, and the hourly cost of that labour (the owner's own time included, at a rate they pick).
- Overheads: monthly rent, utilities, insurance, software, vehicle, and similar, plus the number of units or billable hours expected in a month.
- Other per-sale costs: card fees, delivery, packaging, platform fees.
- The current price, if there is one.
- The margin or profit the owner wants, as a percent.

If any number is missing, ask. Do not guess a cost. If the owner is unsure, give a range question ("is it closer to 5 or 10 a unit?") and label the result an estimate.

## Steps

1. **List inputs in a table** with the owner's figures and units. Confirm the currency.
2. **Overhead per unit** = monthly overheads / units (or billable hours) per month. State the assumption on volume.
3. **Full cost per unit** = materials + labour + overhead per unit + other per-sale costs.
4. **Margin math.** Show both, since they get mixed up:
   - Markup % = (price - cost) / cost
   - Margin % = (price - cost) / price
5. **Target price** = cost / (1 - target margin). Example: cost 60, target margin 40% gives 60 / 0.60 = 100.
6. **Compare** with the current price: profit per unit now, profit at the target price, and the gap.
7. **Break-even** = monthly overheads / (price - variable cost per unit), in units per month.
8. **Sensitivity.** Show the result if materials rise 10% and if volume falls 20%, using the owner's numbers.

## Output format

```
Inputs: table, with anything assumed marked "assumed"
Calculations: each step with the formula and the numbers filled in
Result: current margin, target price, break-even
What would change this: 3 bullets
Questions for the owner
```

## Quality checks

- Re-run every calculation once and confirm the arithmetic.
- Every figure in the output came from the owner or from a formula on those figures.
- Mark clearly whether a percent is markup or margin.
- Include sales tax, VAT or GST only if the owner says how it applies. Otherwise show prices before tax and say so.
- Do not name market prices or competitor prices unless the owner gives them. You may suggest the owner check three local competitors.

## Not in scope

- Changing prices anywhere, or telling customers.
- Tax treatment, deductions or accounting advice. Point these to the owner's accountant.
- Promising that a price will sell. Price is one input among several.

## Notes for service businesses

- Count unbillable time (travel, quotes, admin) in the hours per month, or the hourly rate will come out too low.
- For jobs priced by the hour, show the effective hourly rate after all costs, not just the quoted rate.
- For packages, price each part first, then the bundle, and show the bundle discount in money and percent.

## Worked example

See [references/example.md](references/example.md) for a filled example (fictional Northwind Bakery).

## Trade variants

- **Salon:** price per service from chair time, product used per service and the time between clients. Add a retail margin separately. Booth or room rent goes in overheads.
- **Trades / contractor:** price a job as materials plus markup, labour hours, travel time, equipment wear and a contingency the owner picks (for example 10%). Show the effective hourly rate after unbillable quoting and travel time.
- **Retail shop:** price from the buying cost and the owner's target margin per product line, then check shrinkage (loss, damage) and markdowns. Show margin on a typical basket, not only per item.
- **Food service:** price from plate cost (all ingredients per portion), target food-cost percent, and waste. Show the plate cost and the portion count used.
