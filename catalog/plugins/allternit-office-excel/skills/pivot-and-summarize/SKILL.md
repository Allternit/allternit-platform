---
name: pivot-and-summarize
description: "Summarise a table: totals, averages, counts, top and bottom items, month-over-month change, grouped by a category. Use when the user asks for a pivot table, a breakdown by region or product, a summary, trends, or what stands out in the data."
---

# Pivot and summarize

Answer a question about a table with a summary the user can trace back to the rows.

## Where this works

- In the Allternit add-in for Excel: you can read ranges, write ranges, run formulas, add worksheets, create tables, apply formatting, add data validation, delete rows and create charts in the open workbook.
- On an uploaded .xlsx or .csv: read the sheets, then write the result to a new file or a new sheet in a copy. Say so.
- If a capability is not available in the current session, say what you would have done and give the user the steps to do it by hand.

## Inputs

Ask once for anything missing, then proceed with what you have.

- The question in words (what do you want to know, grouped by what).
- The sheet and range, or the table name.
- Which column is the measure (amount, count, hours) and which are the groups.
- The period or filter, if any.

## Steps

1. Read the headers and a sample of rows. Confirm the measure is numeric and the group columns are consistent (clean first if not; offer the clean-data skill).
2. Restate the question as: measure, grouped by, filtered to. Ask for any missing piece.
3. Pick the method. For a quick answer, write SUMIFS/COUNTIFS/AVERAGEIFS formulas in a summary block. For an interactive view or many groups, create a PivotTable on a new sheet.
4. Write the summary on a new sheet (`Summary`). Do not add a total row inside the source table.
5. Put each group name in its own cell and have the formulas reference it, so the table can be extended by typing a new group.
6. Add a Total row and a check cell: the sum of the groups minus the sum of the whole column should be 0. If not, say why (blank or misspelled groups).
7. Add share of total, and change versus the previous period when the data has dates. Show the formula for each.
8. Sort by the measure, largest first, unless the user wants a fixed order such as months.
9. Write two or three plain observations: the biggest group, the biggest change, anything odd. Each must be a number you can point at.
10. Offer a chart of the result (the charts skill). Do not add one unasked.

## Output format

```
Question: (measure, grouped by, filtered to)
Method: formulas or PivotTable, and where it sits
Summary table (on the new sheet)
Check: groups total vs column total
Observations: 2 or 3, each with its number
Caveats: blanks, excluded rows, assumptions
```

## Rules specific to summaries

- State what was excluded (blank groups, test rows, a date range) and how many rows.
- Do not average averages. Compute from the rows, or weight by the count.
- Percentages: say what the base is ("of total revenue", "of North only").
- If a group has fewer than five rows, say so before drawing a conclusion from it.
- A PivotTable needs a refresh when the source changes; tell the user that.

## Quality checks

- The grand total equals SUM of the source column.
- The count of rows across groups equals the row count of the source.
- A group picked at random matches a manual filter of the source.

## Rules

- Never invent data. If a value, rate, date or column is missing, ask, or leave a clearly marked blank.
- Show every formula in plain text next to what it does, so the user can check it.
- Do not overwrite the user's cells or sheets without saying what will change (sheet, range, how many cells) and getting a yes first.
- Work on a copy: a new sheet, a new column, or a duplicate of the original. Leave the original untouched.
- Mark assumptions in a distinct colour (light yellow fill) or list them on an Assumptions sheet. Never bury an assumption inside a formula.
- If the file is uploaded as .xlsx or .csv rather than open in the add-in, say that you are writing a new file and name it; do not claim the original changed.
- A worked example is in references/example.md.
