---
description: Build a weighted forecast with best, likely and worst cases, commit versus upside, and the gap to target
argument-hint: "<period, for example Q1 or this month>"
---

Build a forecast for: $ARGUMENTS

Inputs. Read open deals from a connected CRM if there is one. Otherwise ask the user to paste or attach them with amount, stage, close date, and owner. Ask for the target (quota or revenue goal) for the period and any closed-won amount so far. Ask whether the user has their own stage probabilities; if not, use the defaults below and say they are defaults.

Default stage weights, to replace with the user's own: early or qualify 10%, discovery or evaluate 25%, proposal 50%, negotiation or contracting 75%, verbal or committed 90%.

Steps:

1. **Scope.** Include only deals with a close date in the period. List deals you left out and why.
2. **Weighted total.** Amount times stage weight, summed. Show the math in a table by stage.
3. **Scenarios.**
   - Worst: closed-won plus committed deals only.
   - Likely: closed-won plus the weighted total.
   - Best: closed-won plus committed deals plus the upside deals.
4. **Commit versus upside.** Commit means late stage with a clear next step and a named decision maker. Upside means anything earlier or with open risk. List each deal with a one-line reason.
5. **Risks.** Deals past close date, stale deals, single-threaded deals, large deals that dominate the number.
6. **Gap to target.** Target minus likely, and what pipeline coverage that implies. Offer options (which deals to push, what to generate) without promising that they work.

Output: summary, scenario table, stage table, commit and upside lists, risk list, gap analysis, and next actions.

Rules: a forecast is an estimate from the data given, not a guarantee. State the assumptions at the top. Do not adjust numbers to hit the target. Do not write to the CRM or send the forecast to anyone; the user does that.

## Output shape

Headings in order: Assumptions, Summary, Scenarios, Pipeline by stage, Commit versus upside, Risk flags, Gap to target, Next actions. Put a table under Scenarios with the three cases and their amounts.

## Quality checks

- The three scenarios are in order: worst at most likely at most best.
- Every deal appears once, in commit, upside, or excluded.
- The weighted total can be rebuilt from the stage table.
- The assumptions section lists the weights used and where they came from.
- No sentence promises that the target will be reached.

## Not in scope

- Revenue recognition, tax, or accounting treatment.
- Changing CRM forecast categories or sending the forecast to leadership.

## Example scenario table

| Case | Basis | Amount |
| --- | --- | --- |
| Worst | Closed-won plus commit only | from data |
| Likely | Closed-won plus weighted pipeline | from data |
| Best | Closed-won plus commit plus upside | from data |

## If the data is incomplete

- Deals without a close date go to a separate "unscheduled" list and stay out of the totals.
- Deals without an amount are listed and excluded; say how many and ask for the figures.
- If stage names do not match the default weights, ask the user to map them, then show the mapping.

## Tone

Plain and cautious. Forecasts are ranges. Show the range, name the three biggest deals that move it, and say what would change the picture.
