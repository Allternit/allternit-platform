# Example: revenue by product line

**User:** Which product lines drove revenue last quarter? Data is table `Sales` (Date, Line, Region, Revenue).

**Restated:** Measure Revenue, grouped by Line, filtered to 2026-07-01 through 2026-09-30.

**Method:** formulas on a new sheet `Summary`, one row per Line (list typed in A5:A9 from the distinct values).

**Formula (B5, filled down):**
`=SUMIFS(Sales[Revenue], Sales[Line], $A5, Sales[Date], ">="&$B$1, Sales[Date], "<="&$B$2)`
with the quarter start in B1 and end in B2 (yellow cells, assumptions: "quarter = Q3 2026").

**Share (C5):** `=B5/$B$10`. **Total (B10):** `=SUM(B5:B9)`.

**Check (B11):** `=B10-SUMIFS(Sales[Revenue], Sales[Date], ">="&$B$1, Sales[Date], "<="&$B$2)` returns 0.

**Observations:**
- Analytics is 41.2% of revenue (212,400 of 515,600).
- Training is the smallest line at 3.1% on 14 rows; too few rows for a trend.
- 6 rows have a blank Line (9,850 revenue) and are not in any group; they show in B12 as "unassigned".

**Ask before writing:** "I will add one sheet, `Summary`. `Sales` is not changed. Go ahead?"
