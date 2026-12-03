# Example: tidy an expenses sheet

**User:** Make `Expenses` look professional and stop people typing a wrong category.

**What I found:** A1:F320 (Date, Vendor, Category, Amount, Paid by, Notes). Dates are in three formats. Amount has 0 to 4 decimals. No header styling. Category has 11 spellings for 6 real categories (Travel, Meals, Software, Office, Training, Other).

**Style plan (nothing applied yet):**
| Range | Change |
| --- | --- |
| A1:F320 | Convert to table `Expenses` (one header row, no blanks) |
| A2:A320 | Date format `yyyy-mm-dd` (values stay the same) |
| D2:D320 | Number format `#,##0.00`, right-aligned |
| A1:F1 | Bold, light grey fill, bottom border; freeze row 1 |
| C2:C320 | Dropdown from `Lists!A2:A7` (Travel, Meals, Software, Office, Training, Other), error: "Pick a category from the list" |

**Not changed:** the 11 Category spellings already in the data. They will show as invalid in the list. I suggest the clean-data skill to map them first.

**Colour key (A322):** yellow = input; white = formula; grey = note.

**Check after applying:** SUM of Amount before 48,213.40, after 48,213.40; 0 cells with changed values.

**Ask before writing:** "I will format `Expenses` as above and add a `Lists` sheet. I will not change any values. Go ahead?"
