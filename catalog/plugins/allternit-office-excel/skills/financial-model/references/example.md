# Example: 12-month cash runway

**User:** We have 180,000 cash. Revenue is 22,000 a month, growing 3% a month. Costs are 31,000 a month, flat. How long does the cash last?

**Layout:**
- `Inputs`: B2 Opening cash 180000 (given); B3 Month-1 revenue 22000 (given); B4 Monthly revenue growth 3% (given); B5 Monthly costs 31000 (given). Yellow fill on B2:B5.
- `Calc`: months 1 to 12 across C1:N1. Row 3 Revenue; row 4 Costs; row 5 Net; row 6 Closing cash.
- `Outputs`: runway in months; month cash first goes below zero.
- `Checks`: closing cash of month 12 = opening cash + sum of net.

**Key formulas:**
- Revenue month 1 (C3): `=Inputs!$B$3`; month 2 onward (D3): `=C3*(1+Inputs!$B$4)`
- Costs (C4): `=-Inputs!$B$5`
- Net (C5): `=C3+C4`
- Closing cash (C6): `=Inputs!$B$2+C5`; (D6): `=C6+D5`
- First negative month (Outputs!B2): `=IFERROR(INDEX(Calc!$C$1:$N$1, MATCH(TRUE, INDEX(Calc!$C$6:$N$6<0,0), 0)), "not within 12 months")`

**Result:** cash is positive for all 12 months under these inputs (closing month 12: 71,400), so the output reads "not within 12 months".

**Sanity pass:** with growth at 0%, closing cash falls by exactly 9,000 a month (22,000 minus 31,000). Matches.

**Assumptions to confirm:** costs stay flat for a year; no tax, no one-off items; revenue grows 3% a month for the whole year, which compounds to about 43% over 12 months.

**Disclaimer (Outputs!A1):** Draft for review. Not financial advice. Figures depend on the assumptions listed on Inputs.

**Ask before writing:** "I will create three new sheets: Inputs, Calc, Outputs (plus Checks). Existing sheets do not change. Go ahead?"
