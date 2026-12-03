---
name: financial-model
description: "Build or extend a simple financial model in a spreadsheet: budget, forecast, loan schedule, unit economics, break-even, or a discounted cash flow. Use when the user asks for a model, projection, scenario, or what-if on financial numbers."
---

# Financial model

Build a model whose structure is obvious: inputs on one sheet, calculations on another, outputs on a third, with every assumption visible. This is a draft for your review, not financial advice.

## Where this works

- In the Allternit add-in for Excel: you can read ranges, write ranges, run formulas, add worksheets, create tables, apply formatting, add data validation, delete rows and create charts in the open workbook.
- On an uploaded .xlsx or .csv: read the sheets, then write the result to a new file or a new sheet in a copy. Say so.
- If a capability is not available in the current session, say what you would have done and give the user the steps to do it by hand.

## Inputs

Ask once for anything missing, then proceed with what you have.

- What the model must answer (for example: monthly cash for 24 months; payback period; value at a discount rate).
- The time unit and horizon (months, quarters, years; how many).
- The inputs the user can give: starting figures, growth, costs, rates. List what is missing.
- The currency and any year-end convention.
- Whether an existing sheet should be extended or a new workbook started.

## Steps

1. State the question the model answers and the outputs it will produce. Ask for missing inputs. Do not fill gaps with typical numbers; if the user wants placeholders, mark them as placeholders.
2. Plan the layout and show it before building: `Inputs`, `Calc`, `Outputs`, optionally `Checks`. Inputs only on `Inputs`; no typed numbers on `Calc` or `Outputs`.
3. Build `Inputs` as a labelled list: name, value, unit, source or note. Colour input cells light yellow, and write "Assumption" in the note column for anything the user did not give you as a fact.
4. Build `Calc` with time across the columns and one line item per row. Each row uses one formula, filled across, that references `Inputs` and the row above or the column to the left.
5. No hardcoded numbers inside formulas. Rates, growth and tax live on `Inputs` and are referenced.
6. Build `Outputs`: the few numbers the user asked for, each pulled by formula, with a one-line label of what it means.
7. Add `Checks`: balance checks, sums that must equal totals, signs that must not flip. Each check shows OK or ERROR, and one cell shows the overall status.
8. For scenarios, add a selector cell on `Inputs` and choose values with INDEX or CHOOSE from a small scenario table. Do not copy sheets for scenarios.
9. Run a sanity pass: set growth to 0 and see if the numbers are flat; double an input and see if the output moves the right way. Report what you saw.
10. Put the disclaimer in the model: a note at the top of `Outputs`, "Draft for review. Not financial advice. Figures depend on the assumptions listed on Inputs."
11. Summarise the result in plain words with the key assumptions beside it, never a bare number.

## Output format

```
Question and outputs
Layout (sheets and what each holds)
Inputs table (name, value, unit, source or assumption)
Key formulas (cell, text, purpose)
Outputs (value, meaning)
Checks (status of each)
Assumptions the user must confirm
Disclaimer line
```

## Rules specific to models

- Do not guess a discount rate, growth rate, tax rate or salary. Ask, or label it an assumption and show how the output changes if it moves.
- Show a sensitivity table (two inputs, a grid of results) when the output depends heavily on one or two assumptions.
- Use consistent signs: cash in positive, cash out negative; say which you chose.
- Do not hide rows or columns with logic in them. No macros.
- Do not describe the output as a forecast of what will happen. Say "under these assumptions".

## Quality checks

- Every number on `Calc` and `Outputs` is a formula.
- Checks all read OK, and one input change flows through to the output.
- Units are stated; a month model is not mixed with annual rates without conversion.

## Rules

- Never invent data. If a value, rate, date or column is missing, ask, or leave a clearly marked blank.
- Show every formula in plain text next to what it does, so the user can check it.
- Do not overwrite the user's cells or sheets without saying what will change (sheet, range, how many cells) and getting a yes first.
- Work on a copy: a new sheet, a new column, or a duplicate of the original. Leave the original untouched.
- Mark assumptions in a distinct colour (light yellow fill) or list them on an Assumptions sheet. Never bury an assumption inside a formula.
- If the file is uploaded as .xlsx or .csv rather than open in the add-in, say that you are writing a new file and name it; do not claim the original changed.
- A worked example is in references/example.md.
