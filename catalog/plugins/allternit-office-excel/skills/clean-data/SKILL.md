---
name: clean-data
description: "Clean messy spreadsheet or CSV data: trim spaces, fix dates and numbers stored as text, standardise names, remove duplicates, fill or flag blanks. Use when the user says clean this up, fix my data, dedupe, or the data will not sort or sum correctly."
---

# Clean data

Turn a messy table into a tidy one without losing anything the user might need, and leave a record of every change.

## Where this works

- In the Allternit add-in for Excel: you can read ranges, write ranges, run formulas, add worksheets, create tables, apply formatting, add data validation, delete rows and create charts in the open workbook.
- On an uploaded .xlsx or .csv: read the sheets, then write the result to a new file or a new sheet in a copy. Say so.
- If a capability is not available in the current session, say what you would have done and give the user the steps to do it by hand.

## Inputs

Ask once for anything missing, then proceed with what you have.

- The sheet and range (or the uploaded file).
- What the data is for (a pivot, a mail merge, an import), so you know what tidy means.
- Which column is the unique key, if there is one.
- Whether it is fine to drop duplicates, or only to flag them.

## Steps

1. Profile before touching anything: row count, column names, type of each column, blanks per column, number of duplicates on the key, and the five most common odd values. Report this first.
2. Copy the raw range to a new sheet named `Raw copy` (or write a new file). All cleaning happens on a second sheet named `Clean`. The original stays as it was.
3. List the fixes you propose, with a count for each (for example: trim spaces in 214 cells; convert 38 text dates; 9 duplicate rows). Ask for a yes on the list.
4. Apply fixes in this order: trim and remove non-printing characters, fix case and spelling variants using a mapping table the user can see, convert text to numbers and dates, split or join columns, then handle duplicates and blanks.
5. For standardising names, build a small two-column mapping (found value, standard value) on a sheet `Mapping`. Use it with a lookup so the change is visible and reversible.
6. For dates, decide the format with the user when day/month order is ambiguous (03/04/2026). Do not guess.
7. For blanks, do not fill with 0 or averages unless asked. Leave blank and flag, or fill with a stated rule.
8. For duplicates, flag first in a helper column (COUNTIFS on the key). Remove only after the user has seen the flagged rows.
9. Write a `Changes` log sheet: what was changed, how many cells, which rule.
10. Re-profile the clean sheet and show before and after counts.

## Output format

```
Profile (before): rows, columns, blanks, duplicates, odd values
Proposed fixes: table (fix, cells affected)
Result (after): same profile, plus rows removed or flagged
Sheets written: Raw copy, Clean, Mapping, Changes
Open questions: items that need the user's decision
```

## Rules specific to cleaning

- Never delete a row without it appearing in the Changes log (with its row number in the raw copy).
- Do not change the meaning of a value: "N/A" is not the same as blank; ask.
- Numbers stored as text: check for thousands separators and currency symbols before converting; keep the currency in its own column.
- Do not merge cells. Do not use colour as the only marker; add a flag column too.
- Keep ID-like values (zip codes, phone numbers, part numbers) as text so leading zeros survive.

## Quality checks

- Row counts add up: raw rows = clean rows + removed rows.
- Totals of numeric columns match between Raw copy and Clean, unless a fix explains the difference.
- No cell in a date column is text; no cell in a number column is text.

## Rules

- Never invent data. If a value, rate, date or column is missing, ask, or leave a clearly marked blank.
- Show every formula in plain text next to what it does, so the user can check it.
- Do not overwrite the user's cells or sheets without saying what will change (sheet, range, how many cells) and getting a yes first.
- Work on a copy: a new sheet, a new column, or a duplicate of the original. Leave the original untouched.
- Mark assumptions in a distinct colour (light yellow fill) or list them on an Assumptions sheet. Never bury an assumption inside a formula.
- If the file is uploaded as .xlsx or .csv rather than open in the add-in, say that you are writing a new file and name it; do not claim the original changed.
- A worked example is in references/example.md.
