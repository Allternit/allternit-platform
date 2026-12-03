---
name: data-validation
description: "Review an analysis for errors before it is shared: methodology, calculations, bias, and whether the numbers are plausible. Use when the user asks you to check, QA or sanity-test an analysis, query, chart or report, or wants it documented so someone else can reproduce it."
---

# Data validation

Check an analysis the way a careful reviewer would, before a stakeholder sees it. The goal is to find what is wrong or unproven, say how serious it is, and say how to fix it.

## Inputs

Required:
- The analysis to check: the report, numbers, chart, query or notebook.

Helpful, ask once and move on if they have none:
- The question it answers and who will read it.
- The data sources and the as-of date.
- Figures to compare against (a dashboard, finance report, last quarter's version).
- How the team defines the key metrics.

If the analysis came from this conversation, you already have the queries. Reread them rather than asking for them again.

## Steps

1. **Pin down the claim.** Write the main conclusion in one sentence. Everything else is checked against it.
2. **Check the data.**
   - Right tables for this question? Data fresh enough, with an as-of date?
   - Gaps in time or missing segments?
   - Null rates in key columns, and how nulls were handled.
   - Duplicates from bad joins or duplicate source rows.
   - Filters: any unintended exclusions?
3. **Check the calculations.**
   - GROUP BY matches the grain of the analysis.
   - Rates use the right denominator, and it is never zero.
   - Compared periods have the same length; partial periods are excluded or labeled.
   - Join types are right (INNER vs LEFT) and many-to-many joins did not inflate counts.
   - Metric definitions match the stakeholders' definitions.
   - Parts add up to the whole, or the gap is explained.
4. **Check plausibility.** Magnitudes, percentages between 0 and 100, trend jumps, and agreement with other known figures. See the red flags below.
5. **Hunt for known pitfalls** (below). Name each one you found with the evidence.
6. **Check the presentation.** Bar charts start at zero, axes have labels and units, titles state the insight with the date range, caveats are written down, and someone else could recreate the result.
7. **Report findings** by severity and offer to fix them.

## Pitfalls to look for

- **Join explosion.** A many-to-many join multiplies rows. Compare `COUNT(*)` before and after each join, and count entities with `COUNT(DISTINCT id)`.
- **Survivorship bias.** Only entities that still exist are in the data. Ask who is not in it: churned users, failed trials, deleted records.
- **Incomplete period.** A half-finished month compared with a full one. Compare full periods or the same number of days.
- **Shifting denominator.** The definition of "eligible" or "active" changed between periods, so the rates are not comparable.
- **Average of averages.** Averaging group averages with unequal sizes is wrong. Example: 100 users at $50 and 10 users at $200 give $63.64 weighted, not $125. Aggregate from raw rows.
- **Timezone mismatch.** UTC events against local-date reports, or different daily cutoffs. Use one timezone and write it down.
- **Circular segments.** Segments defined by the outcome ("users who finished onboarding retain better"). Define segments from what is known before the outcome.

## Plausibility checks

Compare key numbers with known anchors: user counts against known active users, revenue against known recurring revenue, conversion between 0 and 100 percent and close to dashboard figures, segment shares summing to about 100 percent. Also:

1. Compute the same metric two ways and compare.
2. Pick a few single records and trace them by hand.
3. Reverse-check: per-user value times user count should roughly equal the total.
4. Filter to one day, one user or one category and see whether the result makes sense.

Red flags: a metric moving more than 50% period over period with no cause, exact round totals, rates of exactly 0% or 100%, results that confirm the hypothesis perfectly, identical values across periods or segments (the query may be ignoring a dimension).

## Output format

```
# Review: [analysis title]
Verdict: ready to share / share with caveats / fix first
## Main claim
## Issues found (table: severity high/medium/low, what, evidence, suggested fix)
## Checks that passed
## Could not verify (what you lacked access to)
## Caveats to put in front of the reader
```

If the user wants the analysis documented, add: question, data sources with as-of dates, metric and segment definitions, method steps, assumptions and limitations, findings, the queries with comments, and caveats. Code that will be reused gets a header with purpose, assumptions, output and date last validated.

## Rules

- Never invent figures to compare against. If you have no reference number, say so and ask for one.
- State which checks you ran and the query or calculation used. Do not claim a check passed unless you did it.
- Do not change the user's data or queries without saying what changed. Never run write or DDL statements against a database without asking.
- Ask before running expensive queries on a production warehouse. Use counts, samples and date filters.
- Flag small samples, and say when a finding shows correlation but not cause.
- Say "I could not verify this" instead of passing something you could not check.
- A clean review is not a guarantee. Say what was and was not covered.
