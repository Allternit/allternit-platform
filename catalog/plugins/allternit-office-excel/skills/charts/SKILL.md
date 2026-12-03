---
name: charts
description: "Choose and build a chart from spreadsheet data, with a clear title, labelled axes and a readable layout. Use when the user asks for a chart, graph, plot, trend line or visual of their data."
---

# Charts

Pick the chart that answers the question, build it from the real cells, and make it readable.

## Where this works

- In the Allternit add-in for Excel: you can read ranges, write ranges, run formulas, add worksheets, create tables, apply formatting, add data validation, delete rows and create charts in the open workbook.
- On an uploaded .xlsx or .csv: read the sheets, then write the result to a new file or a new sheet in a copy. Say so.
- If a capability is not available in the current session, say what you would have done and give the user the steps to do it by hand.

## Inputs

Ask once for anything missing, then proceed with what you have.

- What the chart should show or answer.
- The range, including the header row.
- Where it should go (a new sheet by default).
- Who will see it (self, team, a slide), which affects size and detail.

## Steps

1. Read the range. Check the headers, that numbers are numbers, and that the categories are in one column or row.
2. Choose the type from the question: change over time is a line; compare categories is a bar or column; share of a whole with few parts is a stacked bar or a pie only when there are at most five parts; relationship between two numbers is a scatter.
3. Avoid 3-D charts, dual axes without a good reason, and more than seven series. Say if the data needs fewer series and offer to group the small ones into Other.
4. Build the chart from a range or table, not pasted values, so it updates with the data.
5. If the source is not chart-ready (wide, with totals mixed in), prepare a small helper range on a new sheet and chart that. Do not reshape the original.
6. Add a title that says the finding or the content ("Revenue by month, 2026"), axis titles with units, and a legend only when there is more than one series.
7. Start bar and column axes at zero. Sort bars by size unless the order is natural (months, stages).
8. Use one colour for one series, and a muted grey with one accent when highlighting a single item. Keep colour-blind-safe pairs.
9. Place the chart beside, not over, the data. Size it so text is legible.
10. Tell the user which range feeds the chart and how to extend it.

## Output format

```
Question the chart answers
Chart type and why
Source range (and helper range, if made)
Where it was placed
Title, axis titles, units
Notes: anything left out or grouped, and why
```

## Rules specific to charts

- Do not chart numbers you have not read from cells.
- Do not smooth, extrapolate or add a forecast line unless asked, and label it a forecast if so.
- If the data has gaps, show the gap; do not connect across missing months silently.
- Truncated axes mislead. If you must truncate, say it in the axis title.

## Quality checks

- Hover or read three points on the chart and compare them to the cells.
- All labels fit; nothing overlaps; the title matches the data.
- The chart still works when a row is added to the source table.

## Rules

- Never invent data. If a value, rate, date or column is missing, ask, or leave a clearly marked blank.
- Show every formula in plain text next to what it does, so the user can check it.
- Do not overwrite the user's cells or sheets without saying what will change (sheet, range, how many cells) and getting a yes first.
- Work on a copy: a new sheet, a new column, or a duplicate of the original. Leave the original untouched.
- Mark assumptions in a distinct colour (light yellow fill) or list them on an Assumptions sheet. Never bury an assumption inside a formula.
- If the file is uploaded as .xlsx or .csv rather than open in the add-in, say that you are writing a new file and name it; do not claim the original changed.
- A worked example is in references/example.md.
