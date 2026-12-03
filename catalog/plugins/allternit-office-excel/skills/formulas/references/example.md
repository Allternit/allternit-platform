# Example: sales by region and month

**User:** I have orders in Sheet `Orders`, A1:E1200 (Date, Region, Rep, Product, Amount). I want total Amount for the region picked in G1 and the month in G2.

**Reading the sheet:** headers in row 1; Date is a real date (checked 5 cells); Amount is numeric; 3 rows have a blank Region.

**Plan:** put two input cells on a new sheet `Calc` (Region in B1, month start date in B2). Write the result in B4. Nothing on `Orders` changes.

**Formula (Calc!B4):**
`=SUMIFS(Orders!$E$2:$E$1200, Orders!$B$2:$B$1200, $B$1, Orders!$A$2:$A$1200, ">="&$B$2, Orders!$A$2:$A$1200, "<"&EDATE($B$2,1))`

**How it works:** sum Amount where Region equals B1 and the date falls on or after the month start and before the next month start.

**Check:** North, 2026-03-01 gives 18,420.50. Three rows picked by hand from `Orders` sum to the same figure.

**Assumptions:** the 3 rows with blank Region are left out of every region total (shown in yellow note cell B6: "3 rows have no region"). Say if they should count somewhere.

**Ask before writing:** "I will add a sheet called Calc and put this formula in B4. Original sheets stay as they are. Go ahead?"
