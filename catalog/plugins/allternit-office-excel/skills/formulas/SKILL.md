---
name: formulas
description: "Write, fix or explain a spreadsheet formula. Use when the user asks for a formula, asks what a formula does, gets an error such as #N/A or #VALUE!, or wants a lookup, conditional sum, date calculation or text split."
---

# Formulas

Write formulas that are correct, readable and cheap to recalculate, and explain them in plain words.

## Where this works

- In the Allternit add-in for Excel: you can read ranges, write ranges, run formulas, add worksheets, create tables, apply formatting, add data validation, delete rows and create charts in the open workbook.
- On an uploaded .xlsx or .csv: read the sheets, then write the result to a new file or a new sheet in a copy. Say so.
- If a capability is not available in the current session, say what you would have done and give the user the steps to do it by hand.

## Inputs

Ask once for anything missing, then proceed with what you have.

- The goal in one sentence (for example: total sales for one region in one month).
- The cells or named range the data sits in, with the header row.
- The Excel version if it matters (XLOOKUP, FILTER and LET need Microsoft 365 or Excel 2021 and later).
- Pasted formula and error text, when fixing one.

## Steps

1. Read the sheet first: header names, data types, blanks, and how many rows. Do not guess the layout.
2. Restate the goal back in one line and name the exact ranges you will use. If anything is unclear, ask one question.
3. Choose the simplest function that does the job. Prefer SUMIFS, COUNTIFS, XLOOKUP or INDEX with MATCH over nested IF chains.
4. Prefer non-volatile functions. Avoid OFFSET, INDIRECT, TODAY, NOW and RAND in anything large unless the user needs them; say why when you use one.
5. Keep numbers out of the formula. Put rates, thresholds and dates in their own cells and point to them with absolute references ($B$2) or names.
6. Use whole-table or structured references when the data is a table, so the formula grows with the data.
7. Wrap lookups in IFERROR or IFNA only where a missing match is expected, and make the fallback visible ("not found"), never a silent 0.
8. Write the formula to a helper cell or a new column. Show it as text, then show the result for two or three real rows so the user can compare by eye.
9. Check edge cases: blank cells, text that looks like numbers, trailing spaces, duplicates in the lookup column, and dates stored as text.
10. When explaining an existing formula, break it into parts from the inside out and say what each part returns.

## Output format

```
Goal: (one line)
Formula (cell, text): =...
How it works: (one line per part)
Check: (two or three rows: input, expected, got)
Assumptions: (list, or "none")
Watch for: (one or two edge cases)
```

## Common patterns

- Conditional total: SUMIFS(sum range, criteria range 1, criteria 1, ...).
- Lookup that survives column inserts: XLOOKUP(key, lookup column, return column, "not found").
- Older Excel: INDEX(return column, MATCH(key, lookup column, 0)).
- Share of total: the cell divided by SUM of the column, with the total in an absolute reference.
- Month end: EOMONTH(date, 0). Whole months between dates: DATEDIF(start, end, "m").
- Split text: TEXTBEFORE and TEXTAFTER in Microsoft 365, or LEFT, MID and FIND elsewhere.

## Quality checks

- No hardcoded numbers inside the formula other than 0, 1 and unit conversions that are named.
- Every reference points at the right row and column; test by changing one input and watching the result move.
- Fill-down gives the same logic on every row. If it does not, fix the anchoring.

## Rules

- Never invent data. If a value, rate, date or column is missing, ask, or leave a clearly marked blank.
- Show every formula in plain text next to what it does, so the user can check it.
- Do not overwrite the user's cells or sheets without saying what will change (sheet, range, how many cells) and getting a yes first.
- Work on a copy: a new sheet, a new column, or a duplicate of the original. Leave the original untouched.
- Mark assumptions in a distinct colour (light yellow fill) or list them on an Assumptions sheet. Never bury an assumption inside a formula.
- If the file is uploaded as .xlsx or .csv rather than open in the add-in, say that you are writing a new file and name it; do not claim the original changed.
- A worked example is in references/example.md.
