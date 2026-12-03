---
name: capacity-plan
description: "Compare expected workload with the people and hours available for the next period, with assumptions shown. Use when the user says capacity plan, do we have enough people, staffing for next month, can we take on more work, or workload versus hours."
---

# Capacity plan

Work out whether the team can do the expected work in the period, and by how much it is over or under. Every number traces to an input the user gave or a stated assumption.

## Inputs

Required:
- The period (a week, a month, a quarter) and the team or function.
- The expected workload, in units the user chooses: orders, tickets, jobs, projects, hours.
- The people and their available hours. If the user gives headcount only, ask for hours per person per period.

Helpful, ask once and move on if they have none:
- Time per unit of work (average and a rough range). Any figure comes from the user or from data they supply.
- Planned time off, holidays, training, meetings and other non-work time.
- Skills or role limits (only some people can do some work).
- Target utilisation, for example 80 percent, and where the number came from.
- Seasonal peaks and known one-off projects.

If a spreadsheet, scheduling tool or ticketing system is connected, read it for volumes and hours before asking.

## Steps

1. **Fix the unit and period.** Say them in the first line of the output.
2. **Compute supply.** Available hours = people x working hours per person - time off - non-work time. Show each term. Then apply the target utilisation: usable hours = available hours x utilisation.
3. **Compute demand.** Required hours = units x hours per unit. If the user gave a range, calculate low, expected and high.
4. **Compare.** Gap = usable hours - required hours. A negative gap is a shortfall. Also express it as people-equivalent: gap / hours per person.
5. **Split by role** when skills differ, so a surplus in one role is not netted against a shortfall in another.
6. **List assumptions.** Every figure that is not a user input or a document figure goes here, marked "Assumption", with how to check it.
7. **Show options** for any shortfall: move work, hire or borrow, extend the period, cut scope, automate, reduce time per unit. Give the effect of each only where it can be calculated from the inputs. Leave decisions to the user.

## Output format

```
# Capacity plan: [Team], [Period]
## Summary (one paragraph: enough or not, by how much, biggest driver)
## Inputs (table: input / value / source (user, document, assumption))
## Supply (formula and working)
## Demand (formula and working, low / expected / high)
## Gap (by role if relevant; shortfall or surplus in hours and people)
## Weekly or monthly view (table, if the period allows)
## Options (table: option / effect on gap, with formula / trade-off / owner)
## Assumptions and what to verify
```

## Rules

- Never invent volumes, handling times, headcount, pay rates or costs. If an input is missing and the user cannot give it, show the plan with that input as a named variable, or use a clearly labelled assumption and show how much the result moves if it is wrong.
- Show the arithmetic. A reader should be able to redo it with a calculator.
- Do not recommend layoffs, reduced hours or changes to someone's pay or schedule. Flag hiring, overtime, pay and labour-law questions (overtime rules, rest periods) for a human owner; this is a draft for review, not legal advice.
- Do not change a schedule, roster or ticket queue in a connected app.
- Be plain about uncertainty: if demand has a wide range, say the plan is sensitive to it.
- Worked example: see [references/example.md](references/example.md).
