---
name: format-and-structure
description: "Format and structure a spreadsheet so it is readable: tables, number formats, header styling, column widths, freeze panes, data validation, sheet layout and naming. Use when the user asks to format, tidy, structure, make it look professional, or add dropdowns or input rules."
---

# Format and structure

Make a sheet easy to read and hard to break, using a small set of consistent styles.

## Where this works

- In the Allternit add-in for Excel: you can read ranges, write ranges, run formulas, add worksheets, create tables, apply formatting, add data validation, delete rows and create charts in the open workbook.
- On an uploaded .xlsx or .csv: read the sheets, then write the result to a new file or a new sheet in a copy. Say so.
- If a capability is not available in the current session, say what you would have done and give the user the steps to do it by hand.

## Inputs

Ask once for anything missing, then proceed with what you have.

- The sheet and range.
- What it is: a data table, a report, a model, a form.
- Any existing style or brand colours to match.
- Who will use it, and whether they will type into it.

## Steps

1. Read the sheet: headers, data types, number ranges, existing formatting, merged cells, hidden rows. Describe what you see in two lines.
2. Propose a short style plan (below) and the exact ranges it touches. Ask for a yes before applying.
3. Convert a data range to a table when it has one header row and no blank rows; name the table clearly (Sales, Customers).
4. Apply number formats to match the meaning: thousands separators for amounts, a fixed number of decimals, percentages as percentages, dates in one unambiguous format, currency symbol only in headers or consistently on all.
5. Style headers: bold, a light fill, a bottom border, wrap text, left-align text and right-align numbers.
6. Set column widths to fit content, freeze the header row (and the first column when there are many columns), and avoid merged cells in data.
7. Colour code with a stated key: light yellow for inputs and assumptions, no fill for formulas, grey for notes. Put the key on the sheet.
8. Add data validation to input cells: dropdown lists for fixed choices, whole number or decimal limits, date ranges. Write an input message and an error message in plain words.
9. Name sheets clearly, order them as Read me, Inputs, Calc, Outputs, and remove nothing; hide nothing.
10. Do a before and after check: no values or formulas changed, only formats and structure. Report any cell that changed.

## Output format

```
What I found
Style plan: ranges and what changes (formats, table, validation, freeze)
Colour key
Validation rules added (cell, rule, message)
Check: values and formulas unchanged
```

## Rules specific to formatting

- Formatting must not change a value. If a number format would hide precision (rounding to whole units), say so.
- Keep to two fonts at most and one accent colour. Match the user's template if they have one.
- Do not colour a cell as the only signal; pair colour with a label or a flag column.
- Data validation does not stop pasted values; tell the user that.
- Do not unmerge, delete or rename anything without listing it in the plan.

## Quality checks

- Print preview or a screenshot of the first screen reads clearly without scrolling sideways.
- Every input cell is coloured per the key and every formula cell is not.
- Dropdown lists point at a range or a table column, not typed values, so they can grow.

## Rules

- Never invent data. If a value, rate, date or column is missing, ask, or leave a clearly marked blank.
- Show every formula in plain text next to what it does, so the user can check it.
- Do not overwrite the user's cells or sheets without saying what will change (sheet, range, how many cells) and getting a yes first.
- Work on a copy: a new sheet, a new column, or a duplicate of the original. Leave the original untouched.
- Mark assumptions in a distinct colour (light yellow fill) or list them on an Assumptions sheet. Never bury an assumption inside a formula.
- If the file is uploaded as .xlsx or .csv rather than open in the add-in, say that you are writing a new file and name it; do not claim the original changed.
- A worked example is in references/example.md.
