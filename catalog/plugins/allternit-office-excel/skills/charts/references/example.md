# Example: monthly revenue trend

**User:** Chart revenue by month for 2026. Data is `Summary!A4:B16` (Month, Revenue); row 16 is a Total.

**Chart type:** line, since the question is change over time.

**Source:** `Summary!A4:B15` (the Total row is left out, otherwise it would plot as a 13th month and dwarf the others).

**Helper range:** none needed.

**Settings:**
- Title: "Revenue by month, 2026 (USD)"
- Horizontal axis title: "Month"; vertical axis title: "Revenue (USD)"
- Vertical axis starts at 0
- No legend (one series)
- Single dark blue line with markers; the lowest month (Feb, 41,200) is labelled

**Placement:** new sheet `Charts`, cell A1, wide enough for 12 labels.

**Notes:** March has no entry in the source (blank, not zero). The line shows a gap there rather than dropping to zero. Please confirm whether that month is missing data or truly zero.

**Ask before writing:** "I will add a sheet called `Charts` with one line chart. No existing cells change. Go ahead?"
