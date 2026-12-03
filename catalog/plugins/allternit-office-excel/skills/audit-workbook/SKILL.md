---
name: audit-workbook
description: "Audit a workbook for errors and risk: #REF!, #DIV/0!, #N/A, circular references, inconsistent formulas, hardcoded numbers in calculations, broken links, hidden sheets. Use when the user asks to check, review, audit, or find mistakes in a spreadsheet."
---

# Audit workbook

Find what is wrong or fragile in a workbook, rank it by risk, and fix nothing until the user agrees. This is a review aid, not a certification that the workbook is correct.

## Where this works

- In the Allternit add-in for Excel: you can read ranges, write ranges, run formulas, add worksheets, create tables, apply formatting, add data validation, delete rows and create charts in the open workbook.
- On an uploaded .xlsx or .csv: read the sheets, then write the result to a new file or a new sheet in a copy. Say so.
- If a capability is not available in the current session, say what you would have done and give the user the steps to do it by hand.

## Inputs

Ask once for anything missing, then proceed with what you have.

- The workbook, or the sheets to cover (default: all).
- What the workbook is used for, so you know which numbers matter most.
- Any known problems or numbers that look off.

## Steps

1. List the sheets, their used ranges, hidden sheets, named ranges, tables and external links. Report this inventory first.
2. Scan every cell with an error value. Group by type (#REF!, #DIV/0!, #N/A, #NAME?, #VALUE!) and sheet. For each group, find the first cell in the chain of precedents where it starts.
3. Look for circular references and say which cells form the loop.
4. Look for inconsistent formulas: in a row or column of similar formulas, find the cell whose formula differs from its neighbours (a different range, a missing anchor, a typed number over a formula).
5. Look for hardcoded numbers: numeric constants inside formulas (other than 0, 1, 100, 12) and typed values in the middle of calculated ranges.
6. Check ranges that stop short: a SUM that misses the last row, or a lookup range that no longer covers the data.
7. Check numbers stored as text, mixed units, merged cells inside data, and volatile functions on large ranges.
8. Check totals against a second route: add the parts a different way and compare. Report any difference with the cells involved.
9. Rank each finding as High (changes a reported number), Medium (will break when data changes), or Low (style or hygiene).
10. Write the findings on a new sheet `Audit` with columns: sheet, cell, issue, why it matters, suggested fix, severity. Do not change the audited sheets.
11. Offer to fix items one group at a time, with a before and after for each, after the user says yes.

## Output format

```
Inventory: sheets, hidden sheets, names, links
Summary: counts by severity
Findings table (also written to the Audit sheet)
Cross-checks run and their result
What was not checked
Suggested fix order
```

## Rules specific to audits

- Report only what you found in cells. Do not say a workbook is "correct" or "error free"; say what you checked and what you did not.
- Quote the cell address and the formula text for every finding, so the user can go and look.
- Do not delete hidden sheets or break links to "clean up".
- If a sheet is protected or too large to read fully, say which part you could not read.
- A number that looks odd is a question for the user, not a confirmed error.

## Quality checks

- Each High finding has a cell address, the formula, and a reason.
- The inventory counts match what the user sees in the sheet tabs.
- Findings are not duplicated; a chain of errors is reported once with its root.

## Rules

- Never invent data. If a value, rate, date or column is missing, ask, or leave a clearly marked blank.
- Show every formula in plain text next to what it does, so the user can check it.
- Do not overwrite the user's cells or sheets without saying what will change (sheet, range, how many cells) and getting a yes first.
- Work on a copy: a new sheet, a new column, or a duplicate of the original. Leave the original untouched.
- Mark assumptions in a distinct colour (light yellow fill) or list them on an Assumptions sheet. Never bury an assumption inside a formula.
- If the file is uploaded as .xlsx or .csv rather than open in the add-in, say that you are writing a new file and name it; do not claim the original changed.
- A worked example is in references/example.md.
