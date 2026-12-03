---
name: spreadsheet
description: "Build, clean, restructure or fix a spreadsheet: set up columns and formulas, tidy messy rows, merge sheets, add totals and charts. Use when the deliverable is a spreadsheet (.xlsx, .csv, Sheets) or someone asks for a tracker, budget, table or formula help. For answering a question from data use data-analysis."
version: 0.1.0
---

# Spreadsheet

Make a spreadsheet that is correct, readable, and easy to change.

## Find out what is needed

1. Is there an existing file? Read it fully first: every sheet, header row,
   formulas, merged cells, hidden rows, and any notes. Never overwrite the
   original; save to a new file name and say so.
2. What is the sheet for, and who uses it? A tracker someone updates daily
   is built differently from a one-time report.
3. What are the inputs (what people type) and the outputs (totals, charts)?
4. What format: .xlsx, .csv, or a connected sheets app?

Ask only for what is missing.

## Build rules

- One table per sheet area, one header row, one record per row, one fact per
  column. No merged cells inside data.
- Put inputs, assumptions and rates in their own labeled cells or sheet,
  and refer to them by cell. No numbers typed into formulas.
- Use formulas, not pasted values, for anything that is calculated.
  Keep formulas short and consistent down a column.
- Give columns clear names and units ("Amount (USD)", "Due date").
- Use real data types: dates as dates, numbers as numbers, not text.
- Add data validation (dropdowns, date ranges) for columns people fill in.
- Freeze the header row, set sensible column widths, format numbers and
  dates, and keep styling light. Highlight inputs differently from outputs.
- Add a short "Notes" area: what the sheet does, who owns it, last updated.

## Cleaning messy data

1. Copy the raw data to a "Raw" sheet and leave it untouched.
2. Work in a "Clean" sheet or file: trim spaces, fix case, standardize
   dates and currencies, split or join columns, remove true duplicates.
3. Do not delete rows silently. Move odd rows to an "Exceptions" list with
   the reason.
4. Report what changed: row counts before and after, how many fixed, how
   many set aside.

## Check before you hand it over

- Totals match a hand check on at least two rows or groups.
- No error values (#REF!, #DIV/0!, #N/A) and no blank cells where a value is required.
- Formulas still work if a row is added.
- Sorting or filtering does not break anything.

## Output

Return the file path, a one-paragraph description of the layout, any
assumptions, and anything that needs the person's decision. If you made
formulas the person must edit, show the key two or three in plain text.

## File types and tools

- Reads and makes: .xlsx, .xlsm, .csv, .tsv. Reads connected sheets (for example a shared spreadsheet) when a connected app provides them.
- Use the connected file tools to open the file and save the result. Run code for bulk cleaning, and keep formulas live in the saved sheet.
- If you cannot write .xlsx, deliver a .csv plus a plain list of the formulas to add, and say that the formatting and live formulas are not in the file.

## Edge cases

- No clear question: ask what decision the sheet supports before you design columns.
- Dates in mixed formats (03/04 can be March or April): ask which, or show the ambiguous rows.
- Numbers stored as text, trailing spaces, merged cells: fix them and list what you changed.
- Money in more than one currency: keep a currency column and never add across currencies.
- A formula needs an assumption (tax rate, growth): put it in a labeled input cell, not inside the formula.
- Totals that do not match the source: stop and report the gap before you format anything.
- Large data (over about 100,000 rows): work in code, and say what you sampled.

Worked example: see [references/example.md](references/example.md).

## Do not

- Do not hard-code results that should be formulas.
- Do not change the meaning of data while cleaning it.
- Do not give financial or tax figures as final; label them as a draft to verify.
