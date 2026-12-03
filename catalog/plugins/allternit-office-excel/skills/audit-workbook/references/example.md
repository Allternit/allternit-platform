# Example: budget workbook review

**User:** Check `Budget 2026.xlsx` before I send it to finance.

**Inventory:** 5 sheets (Inputs, Q1, Q2, Q3, Summary), 1 hidden (`Old`), 3 named ranges, 0 external links.

**Findings (also written to `Audit`):**
| Sheet | Cell | Issue | Why it matters | Fix | Severity |
| --- | --- | --- | --- | --- | --- |
| Summary | C12 | `=SUM(C4:C10)` stops at row 10; data runs to row 11 | Q2 total is short by 4,200 | Extend range to C11 | High |
| Q2 | F7 | typed 18500 over a formula; row neighbours use `=D7*Inputs!$B$3` | Will not update with the rate | Restore formula | High |
| Q1 | H3:H9 | `#DIV/0!` from G column blank in Feb | Shows in the summary chart | IFERROR with a visible "n/a", or fix the input | Medium |
| Q3 | B2 | `=C2*1.07` hardcodes 7% | Rate is not visible | Move to Inputs | Medium |
| Old (hidden) | whole sheet | Not referenced by any formula | Clutter, may confuse | Ask the owner | Low |

**Cross-check:** Summary total (1,284,300) differs from the sum of Q1 to Q3 totals (1,288,500) by 4,200, which is the C12 range issue.

**Not checked:** macros (none present), data in the hidden sheet beyond whether it is referenced.

**Ask before changing:** "Nothing on the original sheets has changed. I added `Audit`. Want me to fix the two High items? I would change Summary!C12 and Q2!F7 and show before and after."
