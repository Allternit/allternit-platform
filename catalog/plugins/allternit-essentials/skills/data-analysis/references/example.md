# Example: data-analysis

Question: "Did the new menu raise average ticket size?"
Data: sales.csv, 4,812 rows, 1 Jul to 31 Oct. Menu changed on 1 Sep.

Checks: 37 rows missing the amount (0.8%), excluded; no duplicates; one currency.

Answer: Average ticket rose from 11.40 to 12.15 (+6.6%), n = 2,204 before, 2,571 after.
Caveat: September had a local festival; the rise may not be the menu. Correlation, not cause.
Method: mean by period, rerunnable in analysis.py. Not tested: seasonality.
