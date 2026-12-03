---
name: data-analysis
description: "Answer a question from data: load a dataset, check it, compute the numbers, and explain what they show and how sure we are. Use when someone has a CSV, spreadsheet, database or export and asks what is in it, why something changed, how things compare, or what the trend is. For building or cleaning the sheet itself use spreadsheet."
version: 0.1.0
---

# Data analysis

Answer the question with numbers that can be checked, and say plainly how
much they can be trusted.

## Start with the question

1. Write the question as a sentence that has a numeric answer, such as
   "Did monthly signups rise after the March change, and by how much?"
   If the person's question is broad, ask what decision it supports.
2. Find the data: files, connected databases or apps. Note the source, the
   date range and who produced it.
3. Define each metric before you compute it (what counts as a "customer",
   a "sale", an "active user") and confirm the definition if it could be
   read two ways.

## Check the data first

Before any analysis, look at:

- Size: rows, columns, date range.
- Missing values per column, and whether they are random or grouped.
- Duplicates, impossible values (negative ages, future dates), mixed units.
- Whether the totals match any known figure (an invoice total, a report).
- Coverage: does the data include everything the question needs?

Report problems and how you handled them. Do not drop rows silently.

## Do the analysis

1. Start simple: totals, averages, medians, counts, by group and by period.
2. Use the median when a few large values pull the average.
3. Compare like with like: same period length, same population.
4. For change over time, show the baseline and the size of the change in
   both absolute and percent terms.
5. Use code to compute, and keep the steps so the result can be rerun.
   Do not do arithmetic by eye on large data.
6. Chart only when it makes the answer clearer: one message per chart,
   labeled axes with units, no truncated axes that exaggerate change.
7. Test your answer against a sanity check: does a sub-total add to the whole?

## Say how sure you are

- Separate what the data shows from why it happened. Correlation is not cause;
  name other explanations you cannot rule out.
- Small groups, short periods and heavy missing data lower confidence. Say so.
- Do not report precision the data does not have: round sensibly.
- If the question cannot be answered from this data, say what is missing.

## Output shape

```
**Answer:** <1 to 3 sentences with the key number(s)>
**Confidence:** high / medium / low, and why

## What the data shows
- <finding with figures>

## Method and data notes
- Source, date range, row counts, definitions, rows excluded and why

## Caveats and next steps
- <what could change the answer, what to check next>
```

Attach the table or chart, and the code or formulas used.

## Edge cases

- Question cannot be answered from the data: say which column or period is missing and what you can answer instead.
- Small sample (under about 30 rows per group): report the numbers, and say the sample is too small to compare groups.
- Many missing values: report how many per column, and show the result with and without those rows.
- Outliers: show the result with and without them, and name the rows.
- A number looks too good: recheck the units, the date range and the join before you report it.
- Several files with different definitions: list the definitions and ask which to use.

## Before you answer

- You can rerun every number from the steps you list.
- The answer states the period, the unit and the row count it covers.
- You stated what the data cannot tell.

Worked example: see [references/example.md](references/example.md).

## Do not

- Do not cherry-pick a period or group that flatters one answer.
- Do not state forecasts as facts or guarantee results.
- Do not expose personal data beyond what the question needs.
- Financial, medical or legal conclusions are drafts for expert review.
