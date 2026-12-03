# Worked example: extract-table

Request: "Get the opening hours table from the clinic's page."

Source: Opening hours - Eastside Clinic - https://eastside.example/hours - captured 2026-12-03 - table: Weekly hours
Rows: 7 read of 7; columns: Day, Opens, Closes, Notes

| Day | Opens | Closes | Notes |
| --- | --- | --- | --- |
| Monday | 8:00 am | 6:00 pm | |
| Tuesday | 8:00 am | 6:00 pm | |
| Saturday | 9:00 am | 12:00 pm | Walk-ins only |
| Sunday | Closed | Closed | |

(first rows shown for brevity; all 7 read)

Flags: Sunday row has a merged cell "Closed" - repeated in both columns.
Notes: the page shows "Holiday hours vary" under the table; not part of the table, not included.
Save as: eastside-hours.csv in your Documents folder - say yes to save.
