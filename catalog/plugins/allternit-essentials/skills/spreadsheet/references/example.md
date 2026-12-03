# Example: spreadsheet

Request: "Track our monthly coffee spend by supplier."

Gizzi asks: months covered, suppliers, a budget to compare? Answer: Jan to Jun, 3 suppliers, budget 1,200 a month.

Sheet "Spend": Month | Supplier | Amount | Currency (a table, one row per purchase).
Sheet "Summary": SUMIFS by month and supplier, a Total column, a Budget input cell (1,200), a Variance column (= Total - Budget).
Inputs are labeled and blue; formulas stay live.
Check: the Summary grand total equals SUM of Spend!C:C (7,340).
Output: coffee-spend.xlsx. If .xlsx cannot be written: a .csv and the formula list.
