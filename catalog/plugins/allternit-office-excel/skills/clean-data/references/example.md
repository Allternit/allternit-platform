# Example: customer list before a mail merge

**User:** Clean `Customers` (A1:F842) so I can mail merge. Name, Email, Phone, City, Signup, Spend.

**Profile (before):** 841 data rows. Email blank in 17. 52 names have leading or trailing spaces. 38 Signup values are text ("3/4/26"). Spend is text with "$" in 120 cells. Duplicate Email: 9 pairs.

**Proposed fixes:**
| Fix | Cells |
| --- | --- |
| Trim names | 52 |
| Convert Signup to dates | 38 (day/month order needed) |
| Strip "$" and convert Spend | 120 |
| Flag duplicate emails (no deletion yet) | 18 rows |
| Standardise City spellings ("Mpls", "Minneapolis ") | 14, mapping on `Mapping` |

**Question:** Is 3/4/26 the 3rd of April or the 4th of March? The other dates in the column say US order. I will use month/day unless you say otherwise.

**Ask before writing:** "I will copy the data to `Raw copy`, write the cleaned table to `Clean`, and add `Mapping` and `Changes`. `Customers` stays untouched. Go ahead?"

**After the yes:** 841 raw rows = 841 clean rows + 0 removed. 18 rows flagged `dup?` for you to review. Spend total matches (412,880.15 in both).
