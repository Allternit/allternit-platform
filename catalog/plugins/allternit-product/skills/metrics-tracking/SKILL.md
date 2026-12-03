---
name: metrics-tracking
description: "Define, review and report product metrics: North Star, health and diagnostic metrics, OKRs, targets and dashboard design. Use when the user says review our metrics, set up OKRs, what should we measure, build a dashboard, or why did this metric move."
---

# Metrics tracking

Help the user choose the right metrics, read them honestly, and report what the data does and does not show.

## Inputs

Required:
- What to do: define metrics, review a period, or design a dashboard.
- The data: pasted numbers, an export, or a connected analytics source. For a review, the period and the comparison period.

Helpful, ask once and move on if they have none:
- The product's goal or North Star, if one exists.
- Known launches, outages, campaigns or seasonal effects in the period.
- Existing targets or OKRs.

Check connected apps (analytics, warehouse, docs) for the numbers before asking the user to paste them.

## Steps

### Defining metrics
1. **Name the goal.** The one outcome the product exists to deliver. Choose a North Star that tracks delivered user value, not activity.
2. **Add health metrics.** A small set covering acquisition, activation, engagement, retention and revenue, as the product needs.
3. **Add diagnostic metrics.** The breakdowns that explain a health metric when it moves (by segment, channel, platform, cohort).
4. **Write each definition.** Name, formula, data source, owner, review cadence. Two people should compute the same number.
5. **Set targets only with a baseline.** If the baseline is unknown, make "establish baseline" the first key result.

### Reviewing a period
1. **Check the data first.** Gaps, tracking changes, partial periods, definition changes. Say what you checked.
2. **Compare.** Period over period and year over year if seasonal. Show absolute and percent change.
3. **Explain with care.** Offer hypotheses for each move, labeled as hypotheses, with the segment cut that would test each.
4. **Separate noise from signal.** Small samples and one-off spikes get flagged, not narrated.
5. **Recommend actions.** Tie each to a metric and say what you would check next.

## Output format

```
# Metrics review: [period]
## Summary (3 sentences)
## Scorecard (table: metric / this period / prior / change / target / status)
## Trends and bright spots
## Areas of concern (with hypotheses, labeled)
## Recommended actions
## Data caveats (what is missing or uncertain)
```

For definition work, return a metric table (name / formula / source / owner / cadence) and draft OKRs with a baseline column.

## Rules

- Never invent figures, baselines, targets or causes. If the data is not there, say so.
- Correlation is not cause. Write "may be driven by", not "was caused by", unless the user has evidence.
- Do not change dashboards or alerts in a connected tool. Propose them as drafts.
- Keep a dashboard to the few numbers someone acts on; leave vanity metrics out.
